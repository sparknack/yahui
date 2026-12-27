//! The agent session service of the source: chat bindings in the catalog,
//! conversation watches (snapshot + patches), history pages and content
//! reads (docs/03-agents/03.03-message-representation.md §8).
//!
//! Nothing here names an agent: the backend's agent kind selects an
//! [`AgentDef`] (reader, session lookup, binding proof) in `yahui-agents`.
//!
//! # Binding (v1 rule)
//!
//! A terminal whose catalog entry has an agent is probed by the binder: the
//! backend's process facts go to the agent's proof, which names the agent
//! process (pid + start time) and its session. The first session resolved
//! for a process is kept for that process's life (switches inside the TUI
//! are not followed); a new process gives a new binding token. A failed
//! probe keeps the binding while the bound process still runs.
//!
//! # Resource bounds
//!
//! - Watched conversations (readers holding a projection): at most
//!   [`AgentConfig::max_readers`]; a reader without watches is dropped after
//!   [`AgentConfig::idle_reader`]; a new watch beyond the bound first evicts
//!   the least recently used idle reader, else fails `resource_limit`.
//! - Memory per conversation: the projection keeps items (bodies up to 32
//!   KiB inline, larger ones as locators re-read from the file on demand),
//!   turns and session facts; no file content beyond that. One content read
//!   caches one rendered body.
//! - File watching: polling. Every [`AgentConfig::poll_interval`] each
//!   watched conversation `stat`s its file and reads what was appended (at
//!   most 8 MiB per read); no inotify, so the cost is one `stat` per watched
//!   file per interval and nothing for unwatched ones.
//! - Binding probes: every [`AgentConfig::bind_interval`], at most
//!   [`AgentConfig::probes_per_tick`] agent terminals (round robin), each one
//!   backend call plus a few process-table reads (`/proc`, libproc) and one
//!   small record read. A settled binding is not probed again (see
//!   [`AgentService::settled`]): per tick it costs one process lookup and
//!   one `stat` of its conversation file. Outside that budget, each
//!   terminal with a launch that is not final (at most one per terminal,
//!   until bound): one probe at a time, every `bind_interval` and at once
//!   when its screen shows the agent (`agent_launch.rs`).
//! - Finding the machine's conversations: a source that has just started
//!   knows none of them until the binder has probed every live terminal
//!   once (or [`INDEX_DEADLINE`] has passed); until then a request naming a
//!   conversation it does not know is refused `index_not_ready` (ask again
//!   later), after that `target_stale` (gone; [`AgentService::not_known`]).
//! - Each watch has the engine's bounded event queue; an overflow closes the
//!   watch with `resync_required` (the client watches again).

use crate::backend::Backend;
use crate::backend::{AgentInput, AGENT_INPUT_CAPABILITY, AGENT_PASTE_CAPABILITY};
use crate::engine::{Engine, RuntimeView, TerminalDecorator, WatchQueue};
use crate::ids::IdKind;
use crate::surface::{self, Page, Surface};
use serde::Serialize;
use serde_json::value::RawValue;
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::Notify;
use tracing::{debug, info, warn};
use yahui_agents::agents::{self, AgentDef};
use yahui_agents::binding::{Env, Moved, ProcessKey, Resolution};
use yahui_agents::follower::Child;
use yahui_agents::{Follower, Update};
use yahui_protocol::agent::*;
use yahui_protocol::catalog::{AgentInfo, Freshness, IdentifiedBy, StatusSource, Terminal, TerminalStatus, TranscriptState, WriteGate};
use yahui_protocol::command::CommandSubmitParams;
use yahui_protocol::{ApiError, ApiErrorCode, CommandId, ConversationId, MachineId, Retry, Revision, TerminalId, WatchId};

#[path = "agent_screen.rs"]
mod screen;
#[path = "agent_commands.rs"]
mod commands;
#[path = "agent_launch.rs"]
mod launching;
#[path = "agent_verify.rs"]
mod verify;
#[path = "agent_server.rs"]
mod attach;
#[path = "agent_server_bind.rs"]
mod server_bind;
use screen::{OwnWrite, ScreenObs};
use yahui_agents::screen::ScreenState;
use yahui_agents::screen::DeliveredPrompt;

#[derive(Debug, Clone)]
pub struct AgentConfig {
    pub max_readers: usize,
    pub idle_reader: Duration,
    pub poll_interval: Duration,
    pub bind_interval: Duration,
    pub probes_per_tick: usize,
    /// How long a settled binding goes without a probe at most.
    pub recheck_interval: Duration,
    pub watch_queue_bytes: usize,
    /// Where the agents keep their files (default: this user's home).
    pub env: Option<Env>,
    /// The attachment store (`~/.yahui/attachments`).
    pub attachments: crate::attachment::AttachmentConfig,
    /// How long a launching agent's input box must stay up before the
    /// launch is `ready` ([`crate::launch::track::READY_HOLD`]).
    pub launch_ready_hold: Duration,
    /// The unheld bindings kept over a restart (`<state-dir>/`
    /// [`UNHELD_FILE`]); `None` keeps them in memory only (tests).
    pub unheld_file: Option<PathBuf>,
    /// The dismissed lapsed requests kept over a restart (`<state-dir>/`
    /// [`DISMISSED_FILE`]); `None` keeps them in memory only (tests).
    pub dismissed_file: Option<PathBuf>,
}

pub use screen::DISMISSED_FILE;
pub use verify::UNHELD_FILE;

impl Default for AgentConfig {
    fn default() -> Self {
        AgentConfig {
            max_readers: 32,
            idle_reader: Duration::from_secs(60),
            poll_interval: Duration::from_millis(250),
            bind_interval: Duration::from_secs(2),
            probes_per_tick: 8,
            recheck_interval: Duration::from_secs(30),
            watch_queue_bytes: 4 * 1024 * 1024,
            env: Env::current(),
            attachments: crate::attachment::AttachmentConfig::default(),
            launch_ready_hold: crate::launch::track::READY_HOLD,
            unheld_file: None,
            dismissed_file: None,
        }
    }
}

/// The binding of one terminal.
#[derive(Clone)]
struct Bind {
    agent: &'static AgentDef,
    process: Option<ProcessKey>,
    conversation: Option<ConversationId>,
    token: Option<BindingToken>,
    reason: &'static str,
    revision: u64,
    observed_at: String,
    /// The bound process now runs another session than the bound one (it
    /// moved with `/new`, `/clear`, `/resume`, a fork …): the chat stays on
    /// the launch session and nothing is sent to it (`session_moved`).
    /// `Moved::Unclear`: it also holds a main thread Yahui cannot place
    /// (`session_unclear`).
    moved: Option<Moved>,
    /// The backend named no agent for the terminal: Yahui identified it by
    /// its own evidence (`agents::identify`) and publishes it.
    detected: bool,
    /// The status the agent wrote for its process, published while the
    /// backend reports none (or `unknown`), whoever named the agent.
    status: Option<(&'static str, String)>,
    /// What the agent wrote about its process's work, kept for as long as
    /// this process stays bound: the bound conversation's tasks and turn it
    /// says ended without a record (03.03 §7.1).
    times: ProcessTimes,
    /// The moment since which the process said no background shell runs,
    /// as the last read of its record showed it: taken into `times` once
    /// the next read shows it again ([`ProcessTimes::take`]).
    shell_seen: Option<i64>,
    /// The last read of the terminal's screen showed messages the agent
    /// holds for after its turn (its queue reader; only an agent whose
    /// records do not own its queue: agy). One of the facts of
    /// [`Bind::works_by_screen`].
    screen_holds: bool,
}

impl Bind {
    /// Whether the backend's idle or done is corrected to `working` (03.03
    /// §7, `activity`): the agent's own process status says it works, and
    /// the bound conversation's record shows the main session's turn
    /// running (`turn_runs`, [`main_turn_runs`]) begun in this process,
    /// whose start is known. An agent that writes no process status gets no
    /// correction, and none while its process runs another session than
    /// the bound one. The agent's own status is `blocked` in a dialog and
    /// `idle` with nothing running, so neither a dialog nor a turn its
    /// record left open is ever working by this.
    fn works_by_record(&self, turn_runs: bool) -> bool {
        turn_runs && self.moved.is_none() && self.times.started_at.is_some() && self.status.as_ref().is_some_and(|(s, _)| *s == "working")
    }

    /// The same correction from the agent's screen, for an agent that
    /// writes no process status: its last read shows messages the agent
    /// holds for after its turn (`screen_holds`), and the bound
    /// conversation's record shows the main session's turn running. agy
    /// holds a typed message only inside a turn, so its held rows are its
    /// own word that it works; Herdr reports it `done` while it waits on a
    /// background command and its scheduled checks with messages held
    /// (agy 1.6.4), so there the screen and the record go over the backend.
    /// None while the process runs another session than the bound one, and
    /// none once the reader closes (`turn_runs` goes with it).
    fn works_by_screen(&self, turn_runs: bool) -> bool {
        turn_runs && self.moved.is_none() && self.screen_holds
    }
}

/// The proof name of a session proved from the file the agent wrote (pi,
/// omp without Herdr's integration): read-only, since an in-TUI `/new` or
/// `/resume` writes no file until the new session's first prompt.

/// How often an unnamed terminal's processes get the open-files listing
/// (the Codex evidence); Claude's record is read at every probe.
const DEEP_EVERY: Duration = Duration::from_secs(30);

/// What the last probe of a terminal saw, for not repeating it while the
/// binding is settled ([`AgentService::settled`]).
struct Probed {
    /// The terminal's agent kind and status as the catalog had them.
    seen: (Option<String>, Option<String>),
    at: Instant,
    /// The bound conversation file's size and modification time at the
    /// last look, and whether they had changed since the look before.
    file: Option<(u64, std::time::SystemTime)>,
    written: bool,
}

fn seen(t: &Terminal) -> (Option<String>, Option<String>) {
    (t.agent.as_ref().map(|a| a.kind.clone()), t.status.as_ref().map(|s| s.state.clone()))
}

/// The backend names the terminal's agent; an agent the catalog carries
/// because Yahui identified it (`process_proof`) is not the backend's.
fn named_by_backend(t: &Terminal) -> bool {
    t.agent.as_ref().is_some_and(|a| a.identified_by != IdentifiedBy::ProcessProof)
}

/// A conversation the source knows: a bound session or a sub-agent
/// transcript found by its parent's reader.
struct Conv {
    agent: &'static AgentDef,
    session_id: String,
    path: Option<PathBuf>,
    parent: Option<ParentLink>,
    terminal: Option<TerminalId>,
    binding: Option<BindingToken>,
    reader: Option<Arc<Mutex<Reader>>>,
    /// Its records show the main session's turn still running
    /// ([`main_turn_runs`]) as of its reader's last read; cleared when the
    /// reader closes, which publishes its terminal again. One of the facts
    /// that correct the backend's word to working ([`Bind::works_by_record`],
    /// [`Bind::works_by_screen`]).
    turn_runs: bool,
    /// Its records say the agent needs a sign-in (`live.auth`) as of its
    /// reader's last read; cleared when the reader closes. Capabilities
    /// and admission both go by it.
    signed_out: bool,
}

impl Conv {
    /// Forgets what its reader knew, as the reader closes. Whether its
    /// terminal must be published again: a working the record derived
    /// ends with it ([`Bind::works_by_record`]).
    fn close_reader(&mut self) -> bool {
        self.reader = None;
        self.signed_out = false;
        std::mem::take(&mut self.turn_runs) && self.terminal.is_some()
    }
}

/// An agent terminal's title as the agent means it: without the marks the
/// agent puts in it for its own state ([`AgentDef::terminal_title`]), so it
/// does not change with every spinner frame while the agent works.
fn agent_title(t: &mut Terminal) {
    let own = t.agent.as_ref().and_then(|a| agents::find(&a.kind)?.terminal_title);
    if let Some(title) = own.zip(t.title.as_deref()).and_then(|(f, s)| f(s)) {
        t.title = Some(title);
    }
}

/// The published status of an agent terminal whose own process status (or
/// held rows on screen) and record agree that the main session works
/// (`works`, [`Bind::works_by_record`], [`Bind::works_by_screen`]):
/// working, derived, while the backend says
/// idle or done. Stop is offered then: the turn is the agent's own work,
/// which its stop key stops.
fn publish_turn(s: &mut TerminalStatus, works: bool) {
    if works && (s.state == "idle" || s.state == "done") {
        s.state = "working".into();
        s.reason = None;
        s.source = StatusSource::Derived;
    }
}

/// Whether something that began at `at` (RFC 3339) began before `then`
/// (Unix ms: a time the bound process wrote, or the end of the agent that
/// started it). Unknown either way: no.
fn began_before(at: Option<&str>, then: Option<i64>) -> bool {
    match (at.and_then(agents::unix_ms_from_rfc3339), then) {
        (Some(at), Some(then)) => at < then,
        _ => false,
    }
}

/// What the bound process wrote about its own work (Unix ms, from
/// [`agents::ProcessRecord`]), as the source keeps it for as long as the
/// same process stays bound; a binding to another process starts with none
/// but the start, read when the binding is made. Applied over what is
/// published, never kept in the records' facts.
///
/// - `started_at`: when it started. It cannot change for one process: kept
///   once read.
/// - `no_shell_since`: the latest moment since which it said no background
///   shell of it runs, taken once two reads in a row show the same moment
///   (a word written for an instant is not taken). A later word (a shell
///   runs, a turn runs) never takes it back, so a shell the rule ended does
///   not come back.
///
/// A failed read keeps both. Only a shell begun before the moment is ended
/// by it: one started during a turn (the process says it works then) or
/// after that word is not. The one race: the record of a shell's end and the
/// process's status are written by different parts of the agent, so the
/// status may say no shell runs before the record has that shell's end;
/// until the record's end is read, the shell shows `interrupted`, then its
/// own end (the rule leaves a final task alone).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct ProcessTimes {
    started_at: Option<i64>,
    no_shell_since: Option<i64>,
}

impl ProcessTimes {
    /// Whether a task of `kind` that began at `at` (RFC 3339), with no end
    /// in its records, ended without a record: it began before the process
    /// started, or it is a background shell begun before the process said
    /// none runs.
    fn ended(&self, kind: &TaskKind, at: Option<&str>) -> bool {
        began_before(at, self.started_at) || (*kind == TaskKind::BackgroundShell && began_before(at, self.no_shell_since))
    }

    /// Takes one read of the process's record (`None`: no record of this
    /// process, which keeps what was taken); `seen`: the moment since which
    /// no shell runs as the read before showed it, replaced by this read's.
    fn take(&mut self, rec: Option<&agents::ProcessRecord>, seen: &mut Option<i64>) {
        let Some(rec) = rec else {
            *seen = None;
            return;
        };
        self.started_at = self.started_at.or(rec.started_at);
        if let Some(t) = rec.no_shell_since.filter(|t| *seen == Some(*t)) {
            self.no_shell_since = self.no_shell_since.max(Some(t));
        }
        *seen = rec.no_shell_since;
    }
}

/// What a conversation's live state is built from besides the records (its
/// own and its sub-agents', which a poll says it read): kept from the last
/// build, so a poll that read no record and finds these the same builds
/// nothing and publishes nothing. No clock is among them: what changes with
/// time alone (a usage limit over at its reset) changes the adapter's facts
/// in its settle step, which runs on every poll, and so comes in as a
/// record read does.
#[derive(Debug, Clone, Default)]
struct LiveInputs {
    /// The bound terminal's status as published; `None`: no terminal, so
    /// no live state.
    status: Option<Option<TerminalStatus>>,
    /// The dialog its screen shows, read under that status (or under
    /// none): the request's id and since when it shows.
    dialog: Option<(yahui_agents::screen::Dialog, RequestId, String, Option<std::time::SystemTime>)>,
    /// The question only the record shows (03.03 §6): the terminal waits
    /// at a prompt its screen shows as no dialog the reader knows, and the
    /// bound process's turn has one open question call. It takes the place
    /// of `dialog`'s request (a dialog of unknown kind).
    asked: Option<Request>,
    /// Codex's queued questions whose turn ended ([`screen::lapsed_queue`]):
    /// a request while neither `dialog` nor `asked` gives one, answered by a
    /// message.
    lapsed: Option<Request>,
    /// The settings its status line shows.
    shown: Vec<Setting>,
    /// The messages its screen shows held ([`screen_held`]).
    held: Vec<QueueEntry>,
    /// The reader's children as read now.
    children: Vec<Child>,
    /// What the bound process wrote about its work.
    process: ProcessTimes,
}

impl LiveInputs {
    /// Whether `o` is the same in everything but the children and the
    /// process's times (compared on their own, once per poll: they also
    /// decide which sub-agents' records are read).
    fn same_besides_work(&self, o: &LiveInputs) -> bool {
        let LiveInputs { status, dialog, asked, lapsed, shown, held, children: _, process: _ } = self;
        *status == o.status && *dialog == o.dialog && *asked == o.asked && *lapsed == o.lapsed && *shown == o.shown && *held == o.held
    }
}

/// Whether the record shows the main session's own turn running: the
/// current turn runs, and did not begin before the bound process started
/// (`process_start`; a turn the record never ended that began before ended
/// with the process before it). The one definition the live state's
/// `turn_id` and `retry` and the working correction go by.
fn main_turn_runs(f: Option<&Follower>, process_start: Option<i64>) -> bool {
    f.and_then(|f| f.projection().current_turn()).is_some_and(|t| t.state == TurnState::Running && !began_before(t.started_at.as_deref(), process_start))
}

/// The admission check by the agent's status for an intent that types no
/// message: a stop, a steer or take-back key (`is_answer`: an answer to a
/// dialog, which goes whatever the status says: Herdr reports some dialogs
/// as `done`). A message is not admitted by status: the delivery reads the
/// screen just before it writes (`check_screen_for_prompt`).
fn admit_key_by_status(state: Option<&str>, is_answer: bool) -> Result<(), ApiError> {
    match state {
        _ if is_answer => Ok(()),
        Some("blocked") => Err(unavailable(UnavailableReason::AtTerminalPrompt, "the agent waits in a dialog in its terminal")),
        Some("working") => Ok(()),
        Some("idle") | Some("done") => Err(unavailable(UnavailableReason::NotWorking, "the agent is not working")),
        _ => Err(unavailable(UnavailableReason::StatusUnknown, "the agent's state is not known")),
    }
}

/// The messages the screen shows held, for `live.queue`: only for an agent
/// whose records do not own its queue (agy). For Claude Code the screen's
/// held rows are only the proof its gestures need (03.03 §7): its record
/// queue, empty included, is the answer. Whatever the terminal's status
/// says: agy draws its held rows only while it holds them, and Herdr may
/// report it `done` meanwhile (a message it holds is not one it dropped).
/// A row it shows cut is tied to one of the prompts Yahui `delivered` there
/// that the record does not show yet, when only one can be it
/// ([`yahui_agents::screen::queue_entries`]).
fn screen_held(def: &AgentDef, screen: &yahui_agents::screen::Screen, delivered: &[DeliveredPrompt]) -> Vec<QueueEntry> {
    match def.queue {
        Some(f) if !def.queue_from_records => yahui_agents::screen::queue_entries(f(screen), delivered),
        _ => Vec::new(),
    }
}

/// A prompt Yahui delivered into a terminal whose agent shows its held
/// messages only on its screen, and where the record stood then (the last
/// item's position): the record shows it once a user message after that
/// holds its text.
#[derive(Debug, Clone)]
struct DeliveredAt {
    prompt: DeliveredPrompt,
    after: Option<u64>,
}

/// How many delivered prompts are kept per terminal (the oldest go first).
const DELIVERED_KEEP: usize = 16;

/// Lets go of the delivered prompts `ds` the record shows: a user message
/// after the prompt's delivery holds its text (white space run together;
/// agy sends held messages on as one message, a line each).
fn let_go_recorded(p: &yahui_agents::projection::Projection, ds: &mut Vec<DeliveredAt>) {
    if ds.is_empty() {
        return;
    }
    let messages: Vec<(Option<u64>, String)> = p
        .items_in_order()
        .into_iter()
        .filter_map(|it| {
            let ItemBody::UserMessage(m) = &it.body else { return None };
            let text: Vec<&str> = m
                .blocks
                .iter()
                .filter_map(|b| match b {
                    Block::Text { body } | Block::Paste { body } => body.text.as_deref(),
                    _ => None,
                })
                .collect();
            Some((p.position_of(&it.id), yahui_agents::screen::squash(&text.join("\n"))))
        })
        .collect();
    ds.retain(|d| {
        let want = yahui_agents::screen::squash(&d.prompt.text);
        !messages.iter().any(|(pos, text)| d.after.is_none_or(|a| pos.is_some_and(|pos| pos > a)) && !want.is_empty() && text.contains(&want))
    });
}

impl AgentService {
    /// Where the record of the conversation an admitted prompt goes to
    /// stands before it is typed (its last item's position), for an agent
    /// whose held messages only its screen shows; `Err` for any other.
    pub fn record_anchor(&self, adm: &Admitted) -> Result<Option<u64>, ()> {
        if adm.def.queue.is_none() || adm.def.queue_from_records || adm.setting.is_some() || !matches!(adm.input, AgentInput::Prompt { .. }) {
            return Err(());
        }
        let reader = self.inner.lock().unwrap().convs.get(&adm.conversation).and_then(|c| c.reader.clone());
        Ok(reader.and_then(|r| {
            let r = r.lock().unwrap();
            let p = r.follower.as_ref()?.projection();
            p.items_in_order().last().and_then(|i| p.position_of(&i.id))
        }))
    }

    /// A prompt delivered (typed and submitted) under `command`, with where
    /// the record stood before ([`Self::record_anchor`]): kept until the
    /// record shows it, so a held message the screen shows cut can be tied
    /// to it (`live.queue`).
    pub fn delivered_prompt(&self, adm: &Admitted, command: &CommandId, after: Option<u64>) {
        let AgentInput::Prompt { text, .. } = &adm.input else { return };
        let mut inner = self.inner.lock().unwrap();
        let ds = inner.delivered.entry(adm.terminal.clone()).or_default();
        ds.push(DeliveredAt { prompt: DeliveredPrompt { command_id: command.clone(), text: text.clone() }, after });
        if ds.len() > DELIVERED_KEEP {
            ds.remove(0);
        }
    }
}

/// The agent's own state for what may be typed into it: Codex's queued
/// question shows while it works (Herdr says blocked). Its tasks never
/// change it (03.03 §7: the main session's state).
fn input_status(s: &TerminalStatus, queued: bool) -> &str {
    match s.state.as_str() {
        "blocked" if queued => "working",
        st => st,
    }
}

struct Reader {
    follower: Option<Follower>,
    /// The generation prefix of this reader (one per reader started for
    /// the conversation: a reader started again restarts its revisions).
    base: String,
    /// The watches and how each reads.
    watches: Vec<(Arc<WatchQueue>, Viewer)>,
    /// The surface view as of the last patch, while a surface watch is
    /// open and the record is found (`crate::surface`).
    surface: Option<Surface>,
    /// The conversation revision clients see (one per patch).
    revision: u64,
    header: Option<Conversation>,
    live: Option<LiveState>,
    capabilities: Capabilities,
    /// Child keys registered as conversations.
    children: std::collections::HashSet<String>,
    /// The call that launched a registered child → its conversation (a
    /// task's `child_conversation`).
    launched: HashMap<ItemId, ConversationId>,
    /// The sub-agents' own records, read while their agents' tasks are
    /// unfinished.
    child_work: ChildWork,
    /// What the live state was last built from.
    built: Option<LiveInputs>,
    /// When the source first saw the terminal's status as it is now (RFC
    /// 3339): the activity's `observed_at` where the status carries no time
    /// of its own (there is none), so a build for another input keeps it.
    status_seen_at: String,
    /// How many times the live state was built.
    #[cfg(test)]
    live_builds: u64,
    last_used: Instant,
}

/// The sub-agents' own records of a conversation, and through them the
/// background shells the sub-agents started: a sub-agent's shell starts
/// only in its own records (Claude Code: a `Bash` `run_in_background` in
/// its transcript; its end is there and in the parent's), and only its own
/// records say whether it went on after an interim report. Only for an agent whose
/// child records carry such work ([`AgentDef::child_records`]), a child's
/// records are read while its agent's task is unfinished: not final, and
/// not ended with the process before the bound one
/// ([`ProcessTimes::ended`]); a finished agent's records are not read again
/// until it is resumed.
///
/// This is how a task ends with its owner (03.03 §7.1): a sub-agent's shell
/// is listed only while its records are read, so stopping or finishing the
/// agent ends every shell it left running, and a shell its records never
/// end that began before the agent's end before its latest resume
/// (`Child::ended_at`, from the parent's record) ended with that run.
#[derive(Default)]
struct ChildWork {
    /// Child key → its records, while its agent's task is unfinished.
    open: BTreeMap<String, Follower>,
}

impl ChildWork {
    /// Opens the records of the `children` whose agents' tasks (`tasks`,
    /// the parent's) are unfinished, where `agent`'s child records carry
    /// work of their own, and closes the others. Whether the set of open
    /// records changed.
    fn open(&mut self, agent: &'static AgentDef, tasks: &BTreeMap<String, Task>, children: &[Child], process: ProcessTimes) -> bool {
        let mut changed = false;
        for ch in children {
            let unfinished = agent.child_records
                && ch.task_id.as_ref().and_then(|t| tasks.get(t.as_str())).is_some_and(|t| !t.state.is_final() && !process.ended(&t.kind, t.started_at.as_deref()));
            if !unfinished {
                changed |= self.open.remove(&ch.key).is_some();
            } else if !self.open.contains_key(&ch.key) {
                self.open.insert(ch.key.clone(), agents::follower(agent, &ch.path, &ch.key, yahui_agents::follower::short_hash(ch.key.as_bytes())));
                changed = true;
            }
        }
        changed
    }

    /// Reads what is new in every open child's records. Whether anything
    /// was read: a change to its projection, or a record written later
    /// than any before ([`Follower::last_at`]: whether its agent went on).
    fn read(&mut self) -> bool {
        let mut read = false;
        for (key, f) in &mut self.open {
            let last = f.last_at();
            // A reset reads the file again from the start, at once.
            for _ in 0..4 {
                match f.poll() {
                    Ok(Update::Reset(_)) => read = true,
                    Ok(Update::Changes(_)) => {
                        read = true;
                        break;
                    }
                    Ok(Update::Nothing) => break,
                    Err(e) => {
                        warn!(child = %key, error = %e, "sub-agent file read failed");
                        break;
                    }
                }
            }
            read |= f.last_at() != last;
        }
        read
    }

    /// The conversation's tasks to publish (03.03 §7.1): the parent's, a
    /// task with no end the bound process says ended ([`ProcessTimes::ended`];
    /// for a sub-agent its current run, which a resume restarts) being
    /// `interrupted` with no end time; then the background shells of each
    /// sub-agent whose records are read, each owned by its agent's task
    /// (`parent_task_id`) and listed only while unfinished: no end in its
    /// records or the parent's (`Facts::unlisted_ends`), not begun before
    /// its agent's end before its latest resume, not ended by the process's
    /// rules. A shell the parent also records,
    /// by its id, is the parent's. A sub-agent the parent's record says is
    /// `waiting_background` runs while its own record has something written
    /// after its latest interim report (`Child::interim_at`): it went on by
    /// itself, and waits again from its next interim report.
    fn tasks(&self, facts: &yahui_agents::projection::Facts, children: &[Child], process: ProcessTimes) -> Vec<Task> {
        let mut went_on: Vec<&str> = Vec::new();
        let mut shells: Vec<Task> = Vec::new();
        for ch in children {
            let (Some(f), Some(key)) = (self.open.get(&ch.key), ch.task_id.as_ref().map(|t| t.as_str())) else { continue };
            if f.last_at().zip(ch.interim_at).is_some_and(|(last, interim)| last > interim) {
                went_on.push(key);
            }
            let owner = facts.tasks.get(key).map(|t| t.id.clone());
            let unfinished = f.projection().facts().tasks.values().filter(|s| {
                s.kind == TaskKind::BackgroundShell
                    && !s.state.is_final()
                    && !facts.unlisted_ends.contains_key(s.id.as_str())
                    && !began_before(s.started_at.as_deref(), ch.ended_at)
                    && !process.ended(&s.kind, s.started_at.as_deref())
            });
            shells.extend(unfinished.map(|s| Task { launched_by: None, parent_task_id: owner.clone(), child_conversation: None, ..s.clone() }));
        }
        let mut out: Vec<Task> = facts
            .tasks
            .iter()
            .map(|(key, t)| {
                let mut t = t.clone();
                if t.state == TaskState::WaitingBackground && went_on.contains(&key.as_str()) {
                    t.state = TaskState::Running;
                }
                if !t.state.is_final() && process.ended(&t.kind, t.started_at.as_deref()) {
                    t.state = TaskState::Interrupted;
                    t.ended_at = None;
                    t.duration_ms = None;
                }
                t
            })
            .collect();
        for s in shells {
            if !out.iter().any(|t| t.id == s.id) {
                out.push(s);
            }
        }
        out
    }
}

struct Inner {
    bindings: BTreeMap<TerminalId, Bind>,
    convs: HashMap<ConversationId, Conv>,
    /// The write gate of each terminal Yahui is typing into or whose last
    /// send has an unknown outcome (architecture §8.3).
    gates: HashMap<TerminalId, Gate>,
    /// What each watched agent terminal's screen showed at its last read
    /// (see `agent_screen.rs` for when screens are read).
    screens: HashMap<TerminalId, ScreenObs>,
    /// The last screen read of each terminal (by native terminal id), for
    /// the settings an agent shows in its status line.
    shown: HashMap<String, Arc<yahui_agents::screen::Screen>>,
    /// Yahui's own write of a message into each terminal, from its first
    /// write (`deliver_prompt`) to the read after the prompt (`after_typed`,
    /// or a bounded time after the gate's release): a read that overlaps
    /// one sees Yahui's text in the box, which is no draft of the user's
    /// ([`AgentService::observe`]). With it, Yahui's own keys that change
    /// the screen ([`screen::Quiet`]), where no read that overlaps them is
    /// recorded and the read after them is: an answer (its dialog opened,
    /// moved or half answered would show as another request for a moment),
    /// `agent.edit_queued` taking messages back (the box holds the
    /// taken-back text only until the take-back empties it; it is no draft
    /// of the user's), a picker walked for a setting, a session check's
    /// panel.
    writes: HashMap<TerminalId, OwnWrite>,
    next_probe: usize,
    /// The round-robin position among terminals the backend names no
    /// agent for.
    next_unnamed: usize,
    /// When each unnamed terminal last got the open-files listing.
    deep: HashMap<TerminalId, Instant>,
    /// What each terminal's last probe saw.
    probed: HashMap<TerminalId, Probed>,
    /// Status values an agent wrote that its adapter does not map, by
    /// terminal, each logged once.
    unmapped_status: std::collections::HashSet<(TerminalId, String)>,
    next_watch: u64,
    /// Readers started so far per conversation (each starts a generation).
    reader_starts: HashMap<ConversationId, u32>,
    /// The agents Yahui is starting, by terminal, until bound
    /// (`Terminal.launch`, `agent_launch.rs`).
    launches: HashMap<TerminalId, launching::Launch>,
    /// When this source started, by the wall clock: an agent started by
    /// hand before it may have had turns this source did not see, and gets
    /// a session check when its launch is adopted (`agent_launch.rs`).
    source_start: std::time::SystemTime,
    /// The agent processes whose session check ran at adoption, in this
    /// run: at most once per process, whatever happens to its launch. Only
    /// processes that ran before the source started get in.
    adoption_checks: std::collections::HashSet<ProcessKey>,
    /// How long an adopted launch exists before that check may run
    /// ([`launching::ADOPTION_CHECK_HOLD`]; tests shorten it).
    adoption_check_hold: Duration,
    /// The session the user checked on the agent's own panel, by terminal
    /// (`agent.verify_session`): it stands while its process holds the
    /// same sessions (`agent_verify.rs`).
    checked: HashMap<TerminalId, verify::Checked>,
    /// The bindings to sessions their process does not hold, kept over a
    /// restart, by terminal (the file's content, `agent_verify.rs`).
    unheld: HashMap<TerminalId, verify::Unheld>,
    /// The turn whose lapsed questions the user dismissed, by conversation,
    /// kept over a restart (the file's content, [`screen::Dismissed`]).
    dismissed: HashMap<ConversationId, TurnId>,
    /// What the screen showed of Codex's queued questions, by terminal
    /// ([`screen::QueueSeen`]: which of the record's pending ones went).
    queues: HashMap<TerminalId, screen::QueueSeen>,
    /// The prompts Yahui delivered into each terminal whose agent shows its
    /// held messages only on its screen, oldest first ([`Delivered`]):
    /// what a held message it shows cut may be (`live.queue`).
    delivered: HashMap<TerminalId, Vec<DeliveredAt>>,
    /// Where each terminal's agent process stands towards its agent's
    /// background server (`agent_server.rs`), by terminal: the process, what
    /// discovery found (`None`: its environment was not readable), when.
    links: HashMap<TerminalId, (ProcessKey, Option<attach::Link>, Instant)>,
    /// The thread name each conversation's agent background server last
    /// gave (`info.title`, applied over its records at every read).
    titles: HashMap<ConversationId, Option<String>>,
    /// Each bound conversation's title as its records give it, for the
    /// catalog ([`RecordTitle`], [`AgentService::refresh_titles`]).
    record_titles: HashMap<ConversationId, RecordTitle>,
    /// The last event of each home's server connection the binder looked
    /// at for switches (connection, sequence number; `agent_server_bind.rs`).
    server_seen: HashMap<PathBuf, (u64, u64)>,
    /// The binder has found this machine's conversations: once the catalog
    /// was read, every live terminal was probed at least once since the
    /// source started (`bind_tick`). Never false again.
    indexed: bool,
}

/// A conversation's title as its records give it, for the catalog
/// (`Terminal.conversation_title`): its reader's `info.title` while it is
/// read ([`AgentService::advance`]), else the agent's bounded read
/// ([`AgentDef::title`]), done again only when the session file changed.
/// A read that finds no title record keeps the title held.
#[derive(Debug, Clone, Default)]
struct RecordTitle {
    title: Option<String>,
    /// The file's stamp at the last bounded read (`None`: never read).
    read_at: Option<FileStamp>,
    /// When the session file was last looked for, while its path is not
    /// known ([`LOCATE_EVERY`]).
    looked_at: Option<Instant>,
}

/// A session file's size and change time, and its write-ahead log's (a
/// database's writes land there first).
type FileStamp = [Option<(u64, std::time::SystemTime)>; 2];

fn file_stamp(path: &std::path::Path) -> FileStamp {
    let one = |p: &std::path::Path| std::fs::metadata(p).ok().map(|m| (m.len(), m.modified().unwrap_or(std::time::UNIX_EPOCH)));
    [one(path), one(&PathBuf::from(format!("{}-wal", path.display())))]
}

/// How often a bound conversation nobody reads, whose session file is not
/// found yet (an agent binds before its first prompt writes it), is looked
/// for again for its title.
const LOCATE_EVERY: Duration = Duration::from_secs(10);

/// How long after the source started a conversation it does not know is at
/// most refused as not found yet (`index_not_ready`), whether or not the
/// binder's first pass has ended ([`AgentService::not_known`]).
const INDEX_DEADLINE: Duration = Duration::from_secs(30);

/// How often a process that is no client of its home's server is looked
/// at again (a server started since).
const DISCOVER_EVERY: Duration = Duration::from_secs(10);

/// A terminal's write gate (only Yahui's own sends; typing in a terminal
/// view is not gated).
#[derive(Debug, Clone, PartialEq, Eq)]
enum Gate {
    /// A send is being delivered.
    Command(CommandId),
    /// A send's outcome is unknown: nothing more is typed until the user
    /// resolves it (`command.resolve`).
    Cleaning(CommandId),
}

/// How a watch reads (`agent.watch`).
#[derive(Debug, Clone, Copy, Default)]
struct Viewer {
    /// A view-only device's watch.
    view_only: bool,
    /// `view: surface`.
    surface: bool,
    /// `preload`: ended (`evicted`) to make room for a watch without it.
    preload: bool,
}

/// One event for a conversation's watches, in the full view and, for a
/// patch while a surface watch is open, in the surface view.
struct Out {
    ty: &'static str,
    full: Payload,
    /// `None`: the event is the same in both views (a reset; a patch while
    /// no record is read, which carries no items).
    surface: Option<Payload>,
}

/// An event's data; `view_only` is the variant a view-only device gets
/// when the event carries capabilities.
struct Payload {
    data: Arc<RawValue>,
    view_only: Option<Arc<RawValue>>,
}

impl Payload {
    fn of(patch: &AgentPatch) -> Payload {
        let view_only = patch.capabilities.as_ref().map(|c| {
            let mut vo = patch.clone();
            vo.capabilities = Some(c.view_only());
            raw(&vo)
        });
        Payload { data: raw(patch), view_only }
    }
}

fn push_all(watches: &mut Vec<(Arc<WatchQueue>, Viewer)>, out: &Out) {
    watches.retain(|(w, v)| {
        let p = match (&out.surface, v.surface) {
            (Some(s), true) => s,
            _ => &out.full,
        };
        let data = match (&p.view_only, v.view_only) {
            (Some(x), true) => x,
            _ => &p.data,
        };
        w.push(out.ty, data)
    });
}

/// Sends a reader's events ([`AgentService::advance`]) to its watches. A
/// reset ends them all (`conversation_reset`): each client watches again,
/// in the new generation.
fn deliver(watches: &mut Vec<(Arc<WatchQueue>, Viewer)>, outs: Vec<Out>) {
    for o in outs {
        push_all(watches, &o);
        if o.ty == AGENT_RESET {
            for (w, _) in watches.iter() {
                w.close_with_reason("conversation_reset");
            }
            watches.clear();
        }
    }
}

pub struct AgentService {
    engine: Arc<Engine>,
    cfg: AgentConfig,
    inner: Mutex<Inner>,
    /// The agents' model and effort choices, read at most every
    /// `CHOICES_TTL` for telling a status line's parts apart.
    choices: Mutex<HashMap<&'static str, (Instant, Arc<Vec<SettingChoices>>)>>,
    /// The agents' own model catalogs (`CatalogDef`), per agent, running
    /// version and folder: when each was asked, and its answer (`None`: it
    /// did not answer).
    catalogs: Mutex<HashMap<commands::CatalogKey, (Instant, Option<Arc<Vec<SettingChoices>>>)>>,
    /// One catalog query at a time (the others then find its answer).
    catalog_query: tokio::sync::Mutex<()>,
    /// The machine's attachment store (`None`: it could not be opened;
    /// nothing can be attached).
    pub attachments: Option<Arc<crate::attachment::AttachmentStore>>,
    /// What each prompt with attachments appended, per conversation, to
    /// show the agent's echo of it with attachment chips.
    sent: Mutex<HashMap<ConversationId, Vec<SentAttachments>>>,
    /// Probe the installed agents now (a launch found no such command).
    launch_probe: Notify,
    /// The agents' background servers, one connection per home in use.
    attach: Arc<attach::Attach>,
    /// When the service started ([`INDEX_DEADLINE`]).
    started: Instant,
}

/// The attachments of one delivered prompt.
struct SentAttachments {
    /// The user's text as sent (`normalised_prompt`: what the outbox
    /// matches).
    text: String,
    /// What was appended to the user's text.
    suffix: String,
    /// The attachments named by path in the text.
    attachments: Vec<yahui_protocol::attachment::AttachmentInfo>,
    /// The images pasted on their own before the text, in that order (the
    /// agent records them as image inputs, not as paths in the text).
    pasted: Vec<yahui_protocol::attachment::AttachmentInfo>,
    /// The pixel size of each image among them ([`image_sizes`]).
    sizes: HashMap<AttachmentId, (u32, u32)>,
    /// Records written before this (RFC 3339) are not its echo.
    after: String,
    at: Instant,
    /// The user message that showed it.
    item: Option<ItemId>,
}

/// Sends remembered per conversation (the oldest go first).
const SENT_MAX: usize = 64;

fn api(code: ApiErrorCode, msg: impl Into<String>, retry: Retry) -> ApiError {
    ApiError::new(code, msg, retry)
}

fn raw<T: Serialize>(v: &T) -> Arc<RawValue> {
    Arc::from(RawValue::from_string(serde_json::to_string(v).expect("serializes")).expect("valid JSON"))
}

/// The main session's activity from the terminal's status. `observed_at`
/// is when that status was first seen as it is: the backend's time, else
/// `seen_at` (when the source first saw it so; there is no status).
fn activity_of(status: Option<&TerminalStatus>, compacting: bool, seen_at: &str) -> Activity {
    let (state, observed, source, label) = match status {
        Some(s) => {
            let state = match s.state.as_str() {
                "idle" | "done" => ActivityState::Idle,
                "working" => ActivityState::Working,
                "blocked" => ActivityState::Waiting,
                "unknown" => ActivityState::Indeterminate,
                other => ActivityState::from(other),
            };
            (state, s.observed_at.clone(), Some(s.source.clone()), s.reason.clone())
        }
        None => (ActivityState::Indeterminate, String::new(), None, None),
    };
    let state = if compacting && state == ActivityState::Working { ActivityState::Compacting } else { state };
    Activity {
        state,
        label,
        turn_id: None,
        since: None,
        observed_at: if observed.is_empty() { seen_at.to_owned() } else { observed },
        freshness: Freshness::Live,
        source,
    }
}

impl AgentService {
    pub fn new(engine: Arc<Engine>, cfg: AgentConfig) -> Arc<AgentService> {
        Self::new_with(engine, cfg, attach::Os::real())
    }

    /// As [`Self::new`], with the operating system the server attachment
    /// reads (tests).
    fn new_with(engine: Arc<Engine>, cfg: AgentConfig, os: attach::Os) -> Arc<AgentService> {
        let weak = Arc::downgrade(&engine);
        let user_home = cfg.env.as_ref().map(|e| e.home.clone()).unwrap_or_default();
        let attach = attach::Attach::new(
            os,
            user_home,
            Arc::new(move || {
                if let Some(e) = weak.upgrade() {
                    e.republish();
                }
            }),
        );
        let attachments = match crate::attachment::AttachmentStore::open(cfg.attachments.clone()) {
            Ok(s) => Some(s),
            Err(e) => {
                warn!(error = %e, "no attachment store: nothing can be attached");
                None
            }
        };
        let unheld = verify::load_unheld(cfg.unheld_file.as_deref());
        let dismissed: Vec<screen::Dismissed> = cfg.dismissed_file.as_deref().and_then(|f| std::fs::read(f).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let svc = Arc::new(AgentService {
            attachments,
            sent: Mutex::new(HashMap::new()),
            engine: engine.clone(),
            cfg,
            inner: Mutex::new(Inner {
                bindings: BTreeMap::new(),
                convs: HashMap::new(),
                gates: HashMap::new(),
                screens: HashMap::new(),
                shown: HashMap::new(),
                writes: HashMap::new(),
                next_probe: 0,
                next_unnamed: 0,
                deep: HashMap::new(),
                probed: HashMap::new(),
                unmapped_status: Default::default(),
                next_watch: 1,
                reader_starts: HashMap::new(),
                launches: HashMap::new(),
                source_start: std::time::SystemTime::now(),
                adoption_checks: Default::default(),
                adoption_check_hold: launching::ADOPTION_CHECK_HOLD,
                checked: HashMap::new(),
                unheld,
                dismissed: dismissed.into_iter().map(|d| (d.conversation_id, d.turn_id)).collect(),
                queues: HashMap::new(),
                delivered: HashMap::new(),
                links: HashMap::new(),
                titles: HashMap::new(),
                record_titles: HashMap::new(),
                server_seen: HashMap::new(),
                indexed: false,
            }),
            choices: Mutex::new(HashMap::new()),
            catalogs: Mutex::new(HashMap::new()),
            catalog_query: tokio::sync::Mutex::new(()),
            launch_probe: Notify::new(),
            attach,
            started: Instant::now(),
        });
        engine.set_decorator(Arc::new(Decorator(Arc::downgrade(&svc))));
        svc
    }

    fn machine(&self) -> &MachineId {
        self.engine.machine_id()
    }

    fn conversation_id(&self, agent: &AgentDef, session: &str, child: Option<&str>) -> ConversationId {
        let mut parts = vec![self.machine().as_str(), agent.kind, session];
        if let Some(c) = child {
            parts.push(c);
        }
        ConversationId::from(self.engine.deriver().derive(IdKind::Conversation, &parts))
    }

    /// Runs the binder, the conversation poller, the launch watcher and
    /// the installed-agent probe forever.
    pub async fn run(self: Arc<Self>) {
        let mut bind = tokio::time::interval(self.cfg.bind_interval);
        let mut poll = tokio::time::interval(self.cfg.poll_interval);
        let mut clean = tokio::time::interval(yahui_protocol::attachment::CLEANUP_INTERVAL);
        bind.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        clean.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        // The probe (a login shell may take seconds) and the launch watcher
        // (a binder round of slow process lookups must not hold back a
        // starting agent's reads) run on their own; they end with this task.
        struct AbortOnDrop(tokio::task::JoinHandle<()>);
        impl Drop for AbortOnDrop {
            fn drop(&mut self) {
                self.0.abort();
            }
        }
        let _probe = AbortOnDrop(tokio::spawn(self.clone().probe_loop()));
        let _launch = AbortOnDrop(tokio::spawn(self.clone().launch_loop()));
        // (The store cleaned up when it opened.)
        clean.tick().await;
        loop {
            tokio::select! {
                _ = bind.tick() => self.bind_tick().await,
                _ = poll.tick() => self.poll_tick().await,
                _ = clean.tick() => {
                    if let Some(s) = self.attachments.clone() {
                        let _ = tokio::task::spawn_blocking(move || s.cleanup()).await;
                    }
                    self.prune_sent();
                }
            }
        }
    }

    // -----------------------------------------------------------------
    // Binding

    /// Probes some terminals and updates their bindings.
    ///
    /// Budget (unchanged by the evidence probes): at most
    /// `probes_per_tick` terminals per tick (8 per 2 s), each one
    /// [`Self::probe`]. Terminals the backend names an agent for come
    /// first; terminals it names none for share the same budget (at least
    /// 2 slots a tick while there are any, else what the named ones leave).
    /// Settled bindings ([`Self::settled`]) are left out, and so are
    /// terminals with a launch that is not final: the launch watcher
    /// probes those on its own schedule (`agent_launch.rs`).
    pub async fn bind_tick(self: &Arc<Self>) {
        // Read before the terminals: a catalog read since does not count.
        let read = self.engine.read_once();
        let all = self.engine.live_terminals();
        let live: std::collections::BTreeSet<TerminalId> = all.iter().map(|t| t.id.clone()).collect();
        let mut changed = false;
        let launching = {
            // Terminals that are gone, or lost the agent the backend named
            // (and no evidence named one), lose their binding.
            let mut inner = self.inner.lock().unwrap();
            let unnamed_ids: std::collections::BTreeSet<&TerminalId> = all.iter().filter(|t| !named_by_backend(t)).map(|t| &t.id).collect();
            let gone: Vec<TerminalId> = inner
                .bindings
                .iter()
                .filter(|(t, b)| !live.contains(*t) || (unnamed_ids.contains(t) && !b.detected))
                .map(|(t, _)| t.clone())
                .collect();
            for t in gone {
                changed |= self.drop_binding(&mut inner, &t);
            }
            inner.deep.retain(|t, _| live.contains(t));
            inner.probed.retain(|t, _| live.contains(t));
            Self::probed_by_launch(&inner)
        };
        let settled = self.settled(&all).await;
        let due = |t: &&Terminal| !settled.contains(&t.id) && !launching.contains(&t.id);
        let named: Vec<&Terminal> = all.iter().filter(|t| named_by_backend(t)).filter(due).collect();
        let unnamed: Vec<&Terminal> = all.iter().filter(|t| !named_by_backend(t)).filter(due).collect();
        let budget = self.cfg.probes_per_tick;
        let u_slots = if unnamed.is_empty() { 0 } else { unnamed.len().min(budget.saturating_sub(named.len()).max(2)).min(budget) };
        let n_slots = named.len().min(budget - u_slots);
        let (n_start, u_start) = {
            let mut inner = self.inner.lock().unwrap();
            let s = (inner.next_probe, inner.next_unnamed);
            inner.next_probe = inner.next_probe.wrapping_add(n_slots);
            inner.next_unnamed = inner.next_unnamed.wrapping_add(u_slots);
            s
        };
        for k in 0..n_slots {
            changed |= self.probe(named[(n_start + k) % named.len()]).await;
        }
        for k in 0..u_slots {
            changed |= self.probe(unnamed[(u_start + k) % unnamed.len()]).await;
        }
        changed |= self.refresh_self_status(self.cfg.env.clone()).await;
        changed |= self.link_servers().await;
        changed |= self.server_tick().await;
        changed |= self.refresh_titles().await;
        {
            let mut inner = self.inner.lock().unwrap();
            if !inner.indexed && read && all.iter().all(|t| inner.probed.contains_key(&t.id)) {
                inner.indexed = true;
                info!(terminals = all.len(), "every live terminal was probed: this machine's conversations are found");
            }
        }
        if changed {
            self.engine.republish();
        }
    }

    /// The refusal of a request naming conversation `id`, which this source
    /// does not know: `index_not_ready` (ask again later) until it has found
    /// this machine's conversations ([`Inner::indexed`], at most
    /// [`INDEX_DEADLINE`] after it started), `target_stale` (gone) after.
    fn not_known(&self, inner: &Inner, id: &ConversationId) -> ApiError {
        if inner.indexed || self.started.elapsed() >= INDEX_DEADLINE {
            api(ApiErrorCode::TargetStale, format!("conversation {id} is not known on this machine"), Retry::AfterResync)
        } else {
            api(ApiErrorCode::IndexNotReady, format!("conversation {id} is not known on this machine yet: its conversations are still being found"), Retry::Safe)
        }
    }

    /// Each bound agent process of an agent with a background server
    /// (`AgentDef.server`): discovered once per process (again every
    /// [`DISCOVER_EVERY`] while it is no client), and its home's connection
    /// kept while it is a client (`agent_server.rs`). Whether a terminal's
    /// link changed.
    async fn link_servers(self: &Arc<Self>) -> bool {
        let todo: Vec<(TerminalId, &'static yahui_agents::server::ServerDef, ProcessKey)> = {
            let mut inner = self.inner.lock().unwrap();
            let Inner { bindings, links, .. } = &mut *inner;
            links.retain(|t, (p, _, _)| bindings.get(t).is_some_and(|b| b.process.as_ref() == Some(p)));
            bindings
                .iter()
                .filter_map(|(t, b)| Some((t.clone(), b.agent.server?, b.process.clone()?)))
                .filter(|(t, _, _)| links.get(t).is_none_or(|(_, l, at)| !l.as_ref().is_some_and(|l| l.client) && at.elapsed() >= DISCOVER_EVERY))
                .collect()
        };
        let mut changed = false;
        if !todo.is_empty() {
            let a = self.attach.clone();
            let found = tokio::task::spawn_blocking(move || todo.into_iter().map(|(t, def, p)| (a.discover(def, p.pid), t, p)).collect::<Vec<_>>()).await.unwrap_or_default();
            let mut inner = self.inner.lock().unwrap();
            for (link, t, p) in found {
                let before = inner.links.insert(t, (p, link.clone(), Instant::now()));
                changed |= before.is_none_or(|(_, l, _)| l != link);
            }
        }
        let needs: Vec<(&'static yahui_agents::server::ServerDef, PathBuf, u32)> = {
            let inner = self.inner.lock().unwrap();
            inner
                .links
                .iter()
                .filter_map(|(t, (p, l, _))| {
                    let l = l.as_ref().filter(|l| l.client)?;
                    Some((inner.bindings.get(t)?.agent.server?, l.home.clone(), p.pid))
                })
                .collect()
        };
        for (def, home, pid) in needs {
            self.attach.need(def, &home, pid);
        }
        changed
    }

    /// The titles of the bound conversations nobody reads
    /// ([`RecordTitle`]): per binder tick, one stat of each one's session
    /// file (and its write-ahead log), and the agent's bounded read
    /// ([`AgentDef::title`]) only when that changed since its last read; a
    /// file not found yet is looked for every [`LOCATE_EVERY`]. Never a
    /// whole record: a conversation with a reader takes the reader's title
    /// ([`Self::advance`]). Whether a title changed.
    pub(crate) async fn refresh_titles(&self) -> bool {
        type Todo = (ConversationId, &'static AgentDef, Option<PathBuf>, String, Option<FileStamp>);
        let todo: Vec<Todo> = {
            let mut inner = self.inner.lock().unwrap();
            let Inner { convs, record_titles, .. } = &mut *inner;
            record_titles.retain(|c, _| convs.get(c).is_some_and(|c| c.terminal.is_some()));
            let mut todo = Vec::new();
            for (id, c) in convs.iter().filter(|(_, c)| c.terminal.is_some() && c.reader.is_none() && c.agent.title.is_some()) {
                let r = record_titles.entry(id.clone()).or_default();
                if c.path.is_none() {
                    if r.looked_at.is_some_and(|at| at.elapsed() < LOCATE_EVERY) {
                        continue;
                    }
                    r.looked_at = Some(Instant::now());
                }
                todo.push((id.clone(), c.agent, c.path.clone(), c.session_id.clone(), r.read_at));
            }
            todo
        };
        if todo.is_empty() {
            return false;
        }
        let env = self.cfg.env.clone();
        let read = tokio::task::spawn_blocking(move || {
            let mut out = Vec::new();
            for (id, def, path, session, before) in todo {
                let Some(path) = path.or_else(|| env.as_ref().and_then(|e| (def.locate)(&session, e))) else { continue };
                let stamp = file_stamp(&path);
                if before == Some(stamp) {
                    continue;
                }
                let Some(title_of) = def.title else { continue };
                let found = title_of(&path, &session);
                out.push((id, path, stamp, found));
            }
            out
        })
        .await
        .unwrap_or_default();
        let mut inner = self.inner.lock().unwrap();
        let Inner { convs, record_titles, .. } = &mut *inner;
        let mut changed = false;
        for (id, path, stamp, found) in read {
            // Still bound, and still nobody reads it.
            let Some(c) = convs.get_mut(&id).filter(|c| c.terminal.is_some() && c.reader.is_none()) else { continue };
            c.path.get_or_insert(path);
            let r = record_titles.entry(id).or_default();
            r.read_at = Some(stamp);
            if let Some(title) = found {
                changed |= r.title != title;
                r.title = title;
            }
        }
        changed
    }

    /// The thread state a connected server reports for the thread a
    /// terminal is bound to (`None`: no server path for it).
    fn server_thread(&self, inner: &Inner, t: &TerminalId) -> Option<attach::ThreadFacts> {
        let b = inner.bindings.get(t)?;
        let (p, link, _) = inner.links.get(t)?;
        let link = link.as_ref().filter(|l| l.client && b.process.as_ref() == Some(p))?;
        let session = b.conversation.as_ref().and_then(|c| inner.convs.get(c)).map(|c| c.session_id.clone())?;
        self.attach.thread(&link.home, &session)
    }

    /// One binding probe of `t`: one `Backend::terminal_process` call
    /// (≤ 4 s) and the proof in a blocking task. Where the backend names
    /// the agent, that agent's proof; else the evidence proof
    /// (`agents::identify`): one record read per candidate process, plus
    /// one open-files listing per candidate at most every [`DEEP_EVERY`]
    /// per terminal. Whether the binding changed (not yet published).
    async fn probe(&self, t: &Terminal) -> bool {
        self.probing(t);
        let env = self.cfg.env.clone();
        if named_by_backend(t) {
            let Some(kind) = t.agent.as_ref().map(|a| a.kind.clone()) else { return false };
            let Some(def) = agents::find(&kind) else {
                return self.set_unavailable(&t.id, None, "agent_unsupported");
            };
            let Some(env) = env else {
                return self.set_unavailable(&t.id, Some(def), "no_home");
            };
            let Some(mut facts) = self.facts_of(t).await else {
                return self.set_unavailable(&t.id, Some(def), "no_process_info");
            };
            facts.agent.get_or_insert(kind);
            let res = tokio::task::spawn_blocking(move || {
                let r = (def.resolve)(&facts, &env);
                debug!(agent = def.kind, root = ?facts.root_pid, candidates = facts.candidates.len(), resolution = ?r, "binding probe");
                r
            })
            .await
            .ok();
            return res.is_some_and(|res| self.apply(&t.id, def, res));
        }
        let Some(env) = env else { return false };
        let Some(facts) = self.facts_of(t).await else { return false };
        let deep = {
            let mut inner = self.inner.lock().unwrap();
            let due = inner.deep.get(&t.id).is_none_or(|at| at.elapsed() >= DEEP_EVERY);
            if due {
                inner.deep.insert(t.id.clone(), Instant::now());
            }
            due
        };
        let found = tokio::task::spawn_blocking(move || {
            let r = agents::identify(&facts, &env, deep);
            debug!(root = ?facts.root_pid, deep, found = ?r.as_ref().map(|(d, _)| d.kind), "evidence probe");
            r
        })
        .await
        .ok()
        .flatten();
        match found {
            Some((def, res)) => {
                let changed = self.apply(&t.id, def, res);
                if let Some(b) = self.inner.lock().unwrap().bindings.get_mut(&t.id) {
                    b.detected = true;
                }
                changed
            }
            None => {
                // A detected agent whose process ended loses its binding;
                // one that still runs keeps it (a failed probe).
                let mut inner = self.inner.lock().unwrap();
                let ended = inner
                    .bindings
                    .get(&t.id)
                    .and_then(|b| b.process.clone())
                    .is_some_and(|p| !yahui_agents::binding::inspect(p.pid).is_some_and(|x| x.start == p.start));
                ended && self.drop_binding(&mut inner, &t.id)
            }
        }
    }

    /// Records that `t` is probed now.
    fn probing(&self, t: &Terminal) {
        let p = Probed { seen: seen(t), at: Instant::now(), file: None, written: false };
        self.inner.lock().unwrap().probed.insert(t.id.clone(), p);
    }

    /// The bound terminals whose last probe still stands, so they are not
    /// probed again: the binding was proved (it has a token) and the
    /// process has not moved off its session; the catalog shows the same
    /// agent and status as at that probe (a status change is where a turn
    /// starts or ends, and with it a session switch shows); the bound
    /// process (pid and start time) still runs; its conversation file did
    /// not just stop being written (it changed at the look before and not
    /// at this one: a turn ended); and the probe is less than
    /// [`AgentConfig::recheck_interval`] old. Per settled terminal and tick
    /// this costs one process lookup and one `stat`, no backend call. A
    /// send does not rely on it: admission proves the binding afresh.
    async fn settled(&self, all: &[Terminal]) -> std::collections::HashSet<TerminalId> {
        let todo: Vec<(TerminalId, ProcessKey, Option<PathBuf>)> = {
            let inner = self.inner.lock().unwrap();
            all.iter()
                .filter_map(|t| {
                    let b = inner.bindings.get(&t.id)?;
                    let p = inner.probed.get(&t.id)?;
                    // A check that no longer stands: the binder says so at once.
                    let lapsed = inner.checked.get(&t.id).is_some_and(|c| !c.stands(Instant::now()));
                    if b.token.is_none() || b.moved.is_some() || lapsed || p.seen != seen(t) || p.at.elapsed() >= self.cfg.recheck_interval {
                        return None;
                    }
                    let path = b.conversation.as_ref().and_then(|c| inner.convs.get(c)).and_then(|c| c.path.clone());
                    Some((t.id.clone(), b.process.clone()?, path))
                })
                .collect()
        };
        if todo.is_empty() {
            return Default::default();
        }
        let looked = tokio::task::spawn_blocking(move || {
            todo.into_iter()
                .map(|(t, p, path)| {
                    let runs = yahui_agents::binding::inspect(p.pid).is_some_and(|x| x.start == p.start);
                    let file = path.and_then(|f| std::fs::metadata(f).ok()).map(|m| (m.len(), m.modified().unwrap_or(std::time::UNIX_EPOCH)));
                    (t, runs, file)
                })
                .collect::<Vec<_>>()
        })
        .await
        .unwrap_or_default();
        let mut inner = self.inner.lock().unwrap();
        let mut out = std::collections::HashSet::new();
        for (t, runs, file) in looked {
            let Some(p) = inner.probed.get_mut(&t) else { continue };
            // The first look after a probe only records the file.
            let written = p.file.is_some() && p.file != file;
            let stopped = p.written && !written;
            (p.file, p.written) = (file, written);
            if runs && !stopped {
                out.insert(t);
            }
        }
        out
    }

    /// What bound agents write for their own process, the status and its
    /// times ([`ProcessTimes::take`]): one small file read per bound
    /// terminal of such an agent and binder tick (`bind_interval`), whether
    /// Yahui detected the agent or the backend named it. Whether the
    /// published terminal may change: its status changed, or its start
    /// became known (the working correction needs it). The word on shells
    /// only feeds the live state: each watched conversation's next read,
    /// every `poll_interval`, publishes the tasks it changes.
    async fn refresh_self_status(&self, env: Option<Env>) -> bool {
        let Some(env) = env else { return false };
        let todo: Vec<(TerminalId, ProcessKey, agents::ProcessRecordReader)> = {
            let inner = self.inner.lock().unwrap();
            inner
                .bindings
                .iter()
                .filter_map(|(t, b)| Some((t.clone(), b.process.clone()?, b.agent.process_record?)))
                .collect()
        };
        if todo.is_empty() {
            return false;
        }
        let read = tokio::task::spawn_blocking(move || todo.into_iter().map(|(t, p, f)| (t, f(&p, &env), p)).collect::<Vec<_>>()).await.unwrap_or_default();
        let mut inner = self.inner.lock().unwrap();
        let mut changed = false;
        for (t, rec, p) in read {
            // A value the adapter does not map: no status (the backend's
            // stands, `unknown` or none), named once per terminal and value.
            let st = match rec.as_ref().and_then(|r| r.status.clone()) {
                Some(Err(word)) => {
                    if inner.unmapped_status.insert((t.clone(), word.clone())) {
                        info!(terminal = %t, value = %word, "the agent wrote a status Yahui does not map");
                    }
                    None
                }
                Some(Ok(s)) => Some(s),
                None => None,
            };
            // Only for the process read (the terminal may be bound to
            // another one since).
            let Some(b) = inner.bindings.get_mut(&t).filter(|b| b.process.as_ref() == Some(&p)) else { continue };
            let start = b.times.started_at;
            b.times.take(rec.as_ref(), &mut b.shell_seen);
            changed |= b.times.started_at != start;
            if b.status.as_ref().map(|s| s.0) != st {
                b.status = st.map(|s| (s, crate::time::now_rfc3339()));
                changed = true;
            }
        }
        changed
    }

    /// The backend's process facts of a terminal (≤ 4 s).
    async fn facts_of(&self, t: &Terminal) -> Option<yahui_agents::binding::ProcessFacts> {
        let (rt, native) = self.engine.locate(IdKind::Terminal, t.id.as_str())?;
        let backend: Arc<dyn Backend> = self.engine.backend().clone();
        tokio::time::timeout(Duration::from_secs(4), backend.terminal_process(&rt.session, &native)).await.ok().flatten()
    }

    fn drop_binding(&self, inner: &mut Inner, t: &TerminalId) -> bool {
        if inner.bindings.remove(t).is_none() {
            return false;
        }
        inner.screens.remove(t);
        inner.checked.remove(t);
        inner.links.remove(t);
        inner.unmapped_status.retain(|(u, _)| u != t);
        for c in inner.convs.values_mut() {
            if c.terminal.as_ref() == Some(t) {
                c.terminal = None;
                c.binding = None;
            }
        }
        true
    }

    fn set_unavailable(&self, t: &TerminalId, agent: Option<&'static AgentDef>, reason: &'static str) -> bool {
        let mut inner = self.inner.lock().unwrap();
        let agent = agent.unwrap_or(&agents::AGENTS[0]);
        match inner.bindings.get_mut(t) {
            Some(b) if b.reason == reason && b.token.is_none() => false,
            Some(b) => {
                // Keep a binding whose process still runs (a failed probe).
                if let Some(p) = &b.process {
                    if b.token.is_some() && yahui_agents::binding::inspect(p.pid).is_some_and(|x| x.start == p.start) {
                        return false;
                    }
                }
                b.token = None;
                b.conversation = None;
                b.process = None;
                b.reason = reason;
                b.revision += 1;
                true
            }
            None => {
                inner.bindings.insert(
                    t.clone(),
                    Bind {
                        agent,
                        process: None,
                        conversation: None,
                        token: None,
                        reason,
                        revision: 1,
                        observed_at: crate::time::now_rfc3339(),
                        moved: None,
                        detected: false,
                        status: None,
                        times: ProcessTimes::default(),
                        shell_seen: None,
                        screen_holds: false,
                    },
                );
                true
            }
        }
    }

    fn apply(&self, t: &TerminalId, def: &'static AgentDef, res: Resolution) -> bool {
        match res {
            Resolution::Bound { ref process, ref session, proof, .. } => {
                let (process, session) = (process.clone(), session.clone());
                {
                    let inner = self.inner.lock().unwrap();
                    if let Some(b) = inner.bindings.get(t) {
                        // v1: the session a process started with stays.
                        if b.process.as_ref() == Some(&process) && b.token.is_some() {
                            let bound = b.conversation.as_ref().and_then(|c| inner.convs.get(c)).map(|c| c.session_id.clone()).unwrap_or_default();
                            // The same session proved again, now by a proof
                            // that shows the session typed input reaches
                            // (Herdr's integration reporting what the
                            // agent's own files showed first): the binding
                            // becomes sendable.
                            if bound == session.session_id && !agents::proof_verified(b.reason) && agents::proof_verified(proof) {
                                drop(inner);
                                let mut inner = self.inner.lock().unwrap();
                                if let Some(b) = inner.bindings.get_mut(t) {
                                    info!(terminal = %t, agent = def.kind, from = b.reason, to = proof, "the binding's proof is verified now");
                                    b.reason = proof;
                                    b.revision += 1;
                                }
                                return true;
                            }
                            // Not moved while the user's check of the bound
                            // session stands and the process holds the same
                            // ones; unclear once it no longer stands. A check
                            // of other sessions or another process is over.
                            let checked = inner.checked.get(t);
                            let over = verify::check_over(&res, &bound, checked);
                            let moved = match verify::moved_unless_checked(&res, &bound, checked, Instant::now()) {
                                Moved::No => None,
                                m => Some(m),
                            };
                            if moved == b.moved && !over {
                                return false;
                            }
                            drop(inner);
                            let mut inner = self.inner.lock().unwrap();
                            if over {
                                inner.checked.remove(t);
                            }
                            if let Some(b) = inner.bindings.get_mut(t).filter(|b| b.moved != moved) {
                                match &moved {
                                    Some(Moved::To(_)) => info!(terminal = %t, agent = def.kind, "the agent moved to another session; the chat stays on its launch session"),
                                    Some(Moved::Unclear(_)) => info!(terminal = %t, agent = def.kind, "the agent holds another session besides its launch session; sending is off"),
                                    _ => {}
                                }
                                b.moved = moved;
                            }
                            return true;
                        }
                    }
                }
                let conv = self.conversation_id(def, &session.session_id, None);
                let token = BindingToken::from(self.engine.deriver().derive(
                    IdKind::Binding,
                    &[t.as_str(), &process.pid.to_string(), &process.start, def.kind, &session.session_id],
                ));
                info!(terminal = %t, agent = def.kind, proof, "agent process bound to its session");
                let (times, shell_seen) = self.kept_for(t, def, &process);
                let mut inner = self.inner.lock().unwrap();
                // A previous conversation of this terminal is no longer bound.
                for c in inner.convs.values_mut() {
                    if c.terminal.as_ref() == Some(t) {
                        c.terminal = None;
                        c.binding = None;
                    }
                }
                let entry = inner.convs.entry(conv.clone()).or_insert(Conv {
                    agent: def,
                    session_id: session.session_id.clone(),
                    path: None,
                    parent: None,
                    terminal: None,
                    binding: None,
                    reader: None,
                    turn_runs: false,
                    signed_out: false,
                });
                if session.path.is_some() {
                    entry.path = session.path.clone();
                }
                entry.terminal = Some(t.clone());
                entry.binding = Some(token.clone());
                let rev = inner.bindings.get(t).map_or(1, |b| b.revision + 1);
                let detected = inner.bindings.get(t).is_some_and(|b| b.detected);
                inner.bindings.insert(
                    t.clone(),
                    Bind {
                        agent: def,
                        process: Some(process),
                        conversation: Some(conv),
                        token: Some(token),
                        reason: proof,
                        revision: rev,
                        observed_at: crate::time::now_rfc3339(),
                        moved: None,
                        detected,
                        status: None,
                        times,
                        shell_seen,
                        screen_holds: false,
                    },
                );
                true
            }
            Resolution::NotStarted { process } => {
                if self.inner.lock().unwrap().bindings.get(t).is_some_and(|b| b.process.as_ref() == Some(&process)) {
                    return false;
                }
                let (times, shell_seen) = self.kept_for(t, def, &process);
                let mut inner = self.inner.lock().unwrap();
                let rev = inner.bindings.get(t).map_or(1, |b| b.revision + 1);
                inner.bindings.insert(
                    t.clone(),
                    Bind {
                        agent: def,
                        process: Some(process.clone()),
                        conversation: None,
                        token: None,
                        reason: "awaiting_first_prompt",
                        revision: rev,
                        observed_at: crate::time::now_rfc3339(),
                        moved: None,
                        detected: false,
                        status: None,
                        times,
                        shell_seen,
                        screen_holds: false,
                    },
                );
                drop(inner);
                // An unheld binding of this process kept over a restart.
                self.restore_unheld(t, def, &process);
                true
            }
            Resolution::Unavailable(r) => self.set_unavailable(t, Some(def), r),
        }
    }

    /// What is kept about `process` for its binding to `t` ([`ProcessTimes`]
    /// and the shell word seen): the binding's own while it is to the same
    /// process; else a binding to another process starts with none but its
    /// start, read from the agent's record now, so no read of its
    /// conversation goes without it (the end rules and the working
    /// correction need it). The word on shells comes from the binder's
    /// reads, a tick apart ([`Self::refresh_self_status`]).
    fn kept_for(&self, t: &TerminalId, def: &AgentDef, process: &ProcessKey) -> (ProcessTimes, Option<i64>) {
        if let Some(b) = self.inner.lock().unwrap().bindings.get(t).filter(|b| b.process.as_ref() == Some(process)) {
            return (b.times, b.shell_seen);
        }
        let started_at = def.process_record.zip(self.cfg.env.as_ref()).and_then(|(read, env)| read(process, env)).and_then(|r| r.started_at);
        (ProcessTimes { started_at, no_shell_since: None }, None)
    }

    /// The chat binding of a terminal as the catalog carries it, and the
    /// agent Yahui is starting in it.
    fn decorate(&self, t: &mut Terminal) {
        agent_title(t);
        let mut inner = self.inner.lock().unwrap();
        Self::decorate_launch(&mut inner, t);
        match inner.gates.get(&t.id) {
            Some(Gate::Command(_)) => t.write_gate = WriteGate::Command,
            Some(Gate::Cleaning(_)) => t.write_gate = WriteGate::Cleaning,
            None => {}
        }
        let Some(b) = inner.bindings.get(&t.id) else { return };
        if t.agent.is_none() {
            if !b.detected {
                return;
            }
            // Identified by Yahui's own evidence (the backend named none).
            t.agent = Some(AgentInfo { kind: b.agent.kind.to_owned(), name: Some(b.agent.name.to_owned()), identified_by: IdentifiedBy::ProcessProof, extra: Default::default() });
            agent_title(t);
        }
        // The agent's own status where the backend reports none it knows
        // (Herdr: `unknown` for a process it does not recognise), whoever
        // named the agent; a status the backend reports stands.
        if let Some((st, at)) = b.status.as_ref().filter(|_| t.status.as_ref().is_none_or(|s| s.state == "unknown")) {
            t.status = Some(TerminalStatus { state: (*st).to_owned(), reason: None, source: StatusSource::ProgramReported, observed_at: at.clone(), extra: Default::default() });
        }
        // The bound thread's run state as the agent's background server
        // reports it, over the backend's: the agent's own word (the
        // backend's stands while there is no server path).
        let server_status = self.server_thread(&inner, &t.id).and_then(|f| f.status).and_then(|(s, at)| Some((s.word()?, at)));
        if let Some((word, at)) = server_status {
            let at = crate::time::format_rfc3339(std::time::UNIX_EPOCH + Duration::from_millis(at.max(0) as u64));
            t.status = Some(TerminalStatus { state: word.to_owned(), reason: None, source: StatusSource::ProgramReported, observed_at: at, extra: Default::default() });
        }
        let b = inner.bindings.get(&t.id).expect("read above");
        // The backend says idle or done while the agent's own status (or,
        // for agy, its held rows on screen) and its record agree that the
        // main session works: working.
        let turn_runs = b.conversation.as_ref().and_then(|c| inner.convs.get(c)).is_some_and(|c| c.turn_runs);
        if let Some(s) = t.status.as_mut() {
            publish_turn(s, b.works_by_record(turn_runs) || b.works_by_screen(turn_runs));
        }
        match (&b.token, &b.conversation) {
            (Some(token), Some(conv)) => {
                t.chat_binding = ChatBinding::Bound {
                    revision: b.revision.into(),
                    token: token.clone(),
                    conversation_id: conv.clone(),
                    agent: AgentOrigin { kind: b.agent.kind.to_owned(), name: Some(b.agent.name.to_owned()), version: None },
                    follow: FollowMode::LaunchSession,
                    observed_at: Some(b.observed_at.clone()),
                    session_id: inner.convs.get(conv).map(|c| c.session_id.clone()).filter(|s| !s.is_empty()),
                };
                t.active_conversation_id = Some(conv.clone());
                // Its title: the thread's name where the agent's server
                // names it (the name it last gave while there is no server
                // path, as `info.title`), else its records'.
                let named = self.server_thread(&inner, &t.id).map(|f| f.name).or_else(|| inner.titles.get(conv).cloned());
                let title = named.unwrap_or_else(|| inner.record_titles.get(conv).and_then(|r| r.title.clone()));
                t.conversation_title = title.filter(|s| !s.trim().is_empty());
                let has_file = inner.convs.get(conv).is_some_and(|c| c.path.is_some());
                t.transcript_state = if has_file { TranscriptState::Ready } else { TranscriptState::Locating };
            }
            _ => {
                let remedies = agents::remedies(b.agent, b.reason)
                    .into_iter()
                    // The check names the session the agent process's
                    // typed input reaches: offered only where that process
                    // is known (`admit_check`).
                    .filter(|(kind, _)| *kind != "verify_session" || b.process.is_some())
                    .map(|(kind, command)| BindingRemedy { kind: kind.to_owned(), command: command.map(str::to_owned) })
                    .collect();
                t.chat_binding = ChatBinding::Unavailable { revision: b.revision.into(), reason: b.reason.to_owned(), remedies };
            }
        }
    }

    // -----------------------------------------------------------------
    // Watching

    fn header(&self, id: &ConversationId, c: &Conv, generation: &str) -> Conversation {
        Conversation {
            id: id.clone(),
            machine_id: self.machine().clone(),
            agent: AgentOrigin { kind: c.agent.kind.to_owned(), name: Some(c.agent.name.to_owned()), version: None },
            generation: generation.to_owned(),
            terminal_id: c.terminal.clone(),
            binding: c.binding.clone(),
            session_id: Some(c.session_id.clone()),
            parent: c.parent.clone(),
        }
    }

    /// The live state of a bound conversation, from its records and the
    /// other inputs `i`; its terminal's status (read without the service
    /// lock: the engine calls the decorator under its own lock) is already
    /// corrected where the agent's own status and record say the main
    /// session works ([`Self::decorate`]); `turn_runs`: the record shows
    /// the main session's own turn running ([`main_turn_runs`]).
    fn live_of(r: &Reader, i: &LiveInputs, turn_runs: bool) -> Option<LiveState> {
        let status = i.status.as_ref()?;
        // A request exists while the screen shows its dialog; while it
        // shows none the reader knows, the question only the record shows;
        // with neither, Codex's queued questions whose turn ended.
        let mut requests: Vec<Request> = match &i.asked {
            Some(q) => vec![q.clone()],
            None => i
                .dialog
                .iter()
                .map(|(d, id, since, due)| Request { deadline: due.map(crate::time::format_rfc3339), ..screen::request_of(id.clone(), since, d, r.follower.as_ref().map(|f| f.projection())) })
                .collect(),
        };
        if let Some(l) = &i.lapsed {
            // The record read after the turn ended, the screen not yet: the
            // panel's request is the lapsed one.
            for q in requests.iter_mut().filter(|q| q.id == l.id) {
                *q = l.clone();
            }
            if requests.is_empty() {
                requests.push(l.clone());
            }
        }
        let none = yahui_agents::projection::Facts::default();
        let facts = r.follower.as_ref().map_or(&none, |f| f.projection().facts());
        // The main session's state; its tasks never make it working.
        let mut activity = activity_of(status.as_ref(), facts.compacting, &r.status_seen_at);
        activity.turn_id = r.follower.as_ref().and_then(|f| f.projection().current_turn_id().cloned()).filter(|_| turn_runs);
        let tasks = r
            .child_work
            .tasks(facts, &i.children, i.process)
            .into_iter()
            .map(|mut task| {
                task.child_conversation = task.launched_by.as_ref().and_then(|by| r.launched.get(by)).cloned();
                task
            })
            .collect();
        Some(LiveState {
            activity,
            requests,
            // The record's queue (Claude Code), else what the screen shows
            // held (agy: `screen_held`, empty for an agent whose records
            // own the queue).
            queue: if facts.queue.is_empty() { i.held.clone() } else { facts.queue.clone() },
            plan: facts.plan.clone(),
            tasks,
            goal: facts.goal.clone(),
            schedules: facts.schedules.clone(),
            // A wait set before the bound process started is not its own.
            limit: facts.live_limit(i.process.started_at),
            retry: if turn_runs { facts.retry.clone() } else { None },
            settings: i.shown.clone(),
            auth: facts.auth.clone(),
        })
    }

    /// What a control device can do on a conversation now (03.03 §7.3).
    /// `t`: its terminal as published; `rt`: that terminal's runtime;
    /// `gate`: the terminal's write gate. Answering requests is not offered
    /// in this phase; nothing can be attached.
    /// `signed_out`: the live state's `auth` is present. `asked`: a
    /// question only the record shows is pending (03.03 §6), answered from
    /// Yahui (`Some(true)`: by a row's number) or in the terminal.
    #[allow(clippy::too_many_arguments)]
    fn capabilities_of(
        c: &Conv,
        t: Option<&Terminal>,
        rt: Option<&RuntimeView>,
        gate: Option<&Gate>,
        obs: Option<&ScreenObs>,
        moved: Option<Moved>,
        unverified: bool,
        signed_out: bool,
        asked: Option<bool>,
    ) -> Capabilities {
        let unclear = moved.is_some();
        let mut caps = Self::capabilities_inner(c, t, rt, gate, obs, moved, signed_out, asked);
        // A session proved from the agent's own file: nothing is typed (an
        // in-TUI `/new` writes no file until its first prompt); Stop stays.
        if unverified {
            for k in [PROMPT_SUBMIT, REQUEST_ANSWER] {
                let had = caps.allows(k) || caps.unavailable.contains_key(k);
                caps.available.retain(|x| x != k);
                if had {
                    caps.unavailable.insert(k.into(), UnavailableReason::SessionUnverified);
                }
            }
        }
        // Attachments follow the prompt: listed while a prompt can be sent
        // at all (now, or once the agent is ready for it).
        let prompt_possible = caps.allows(PROMPT_SUBMIT)
            || caps
                .unavailable
                .get(PROMPT_SUBMIT)
                .is_some_and(|r| !matches!(r, UnavailableReason::ReadOnlyChild | UnavailableReason::SessionUnverified | UnavailableReason::NotBound));
        if prompt_possible {
            caps.attachments = c.agent.input.and_then(|i| i.attachments).map(attachment_policy);
        }
        // Send off on Yahui's own reading of the screen or state: it may be
        // sent anyway (a device that may only view gets none: `view_only()`).
        if caps.unavailable.get(PROMPT_SUBMIT).is_some_and(UnavailableReason::overridable) {
            caps.overridable.push(PROMPT_SUBMIT.into());
        }
        // `agent.steer` (an agent with a steer gesture): sending's
        // conditions while the agent works; the source checks the screen
        // for a held message when it is asked.
        // `agent.edit_queued` (an agent with a take-back gesture): the same.
        for (kind, has) in [
            (AGENT_STEER, c.agent.input.is_some_and(|i| i.steer_key.is_some())),
            (AGENT_EDIT_QUEUED, c.agent.input.is_some_and(|i| i.take_back_key.is_some())),
        ] {
            if !has || c.parent.is_some() {
                continue;
            }
            match (caps.allows(PROMPT_SUBMIT), caps.allows(AGENT_INTERRUPT)) {
                (true, true) => caps.available.push(kind.into()),
                (true, false) => {
                    caps.unavailable.insert(kind.into(), UnavailableReason::NotWorking);
                }
                _ => {
                    if let Some(r) = caps.unavailable.get(PROMPT_SUBMIT).copied() {
                        caps.unavailable.insert(kind.into(), r);
                    }
                }
            }
        }
        // `setting.set` types like a prompt: it shares the prompt's
        // availability, for an agent with session-scoped setting commands.
        if c.agent.switch.is_some() && c.parent.is_none() {
            if caps.allows(PROMPT_SUBMIT) {
                caps.available.push(SETTING_SET.into());
            } else if let Some(r) = caps.unavailable.get(PROMPT_SUBMIT).copied() {
                caps.unavailable.insert(SETTING_SET.into(), r);
            }
        }
        // `agent.verify_session` (an agent that names its session on its
        // screen): while the bound process holds another session besides
        // the bound one (`session_moved`, `session_unclear`), the check
        // that binds the chat to the one typed input reaches.
        if unclear && c.agent.session_check.is_some() && c.parent.is_none() && c.binding.is_some() {
            match verify::check_unavailable(t, rt, gate, obs) {
                None => caps.available.push(AGENT_VERIFY_SESSION.into()),
                Some(r) => {
                    caps.unavailable.insert(AGENT_VERIFY_SESSION.into(), r);
                }
            }
        }
        // `agent.reread`: whenever the source reads a record for it.
        if c.path.is_some() {
            caps.available.push(AGENT_REREAD.into());
        }
        caps
    }

    #[allow(clippy::too_many_arguments)]
    fn capabilities_inner(c: &Conv, t: Option<&Terminal>, rt: Option<&RuntimeView>, gate: Option<&Gate>, obs: Option<&ScreenObs>, moved: Option<Moved>, signed_out: bool, asked: Option<bool>) -> Capabilities {
        let mut caps = Capabilities::default();
        // What the screen showed under the status the terminal has now.
        let status = t.and_then(|t| t.status.as_ref()).map(|s| s.state.clone());
        let screen = obs.filter(|o| o.status == status || o.status.is_none()).map(|o| &o.state);
        let dialog = screen.and_then(ScreenState::dialog);
        // `request.answer` is listed while a request is pending: a dialog's,
        // the question only the record shows, or Codex's queued questions
        // whose turn ended (`asked`: whether that one is answered here).
        let answer = c.agent.screen.is_some() && (dialog.is_some() || asked.is_some());
        let intents: &[&str] = if answer { &[PROMPT_SUBMIT, AGENT_INTERRUPT, REQUEST_ANSWER] } else { &[PROMPT_SUBMIT, AGENT_INTERRUPT] };
        let all = |r: UnavailableReason, caps: &mut Capabilities| {
            for k in intents {
                caps.unavailable.insert((*k).into(), r);
            }
        };
        if c.parent.is_some() {
            all(UnavailableReason::ReadOnlyChild, &mut caps);
            return caps;
        }
        if c.agent.input.is_none() {
            return caps;
        }
        let (Some(t), Some(_), Some(rt)) = (t, &c.binding, rt) else {
            all(UnavailableReason::NotBound, &mut caps);
            return caps;
        };
        if !rt.capabilities.iter().any(|k| k == AGENT_INPUT_CAPABILITY) {
            return caps;
        }
        if !rt.live {
            all(UnavailableReason::Offline, &mut caps);
            return caps;
        }
        match moved {
            Some(Moved::To(_)) => {
                all(UnavailableReason::SessionMoved, &mut caps);
                return caps;
            }
            Some(Moved::Unclear(_)) => {
                all(UnavailableReason::SessionUnclear, &mut caps);
                return caps;
            }
            _ => {}
        }
        // The command holding the gate goes with the reason, whichever
        // device sent it (`gate_command`: another device's unknown outcome
        // can be resolved from here; `view_only()` clears it).
        match gate {
            Some(Gate::Command(id)) => {
                all(UnavailableReason::InputBusy, &mut caps);
                caps.gate_command = Some(id.clone());
                return caps;
            }
            Some(Gate::Cleaning(id)) => {
                all(UnavailableReason::OutcomeUnknown, &mut caps);
                caps.gate_command = Some(id.clone());
                return caps;
            }
            None => {}
        }
        if answer {
            match dialog {
                _ if asked == Some(true) => caps.available.push(REQUEST_ANSWER.into()),
                Some(d) if d.answerable() => caps.available.push(REQUEST_ANSWER.into()),
                _ => {
                    caps.unavailable.insert(REQUEST_ANSWER.into(), UnavailableReason::AnswerInTerminal);
                }
            }
        }
        // Send is offered unless a known hard block stands (03.03 §7.3): a
        // sign-in, a dialog (its request card), a draft or a menu in the
        // terminal, a terminal that shows no session, or the backend's own
        // `blocked` without Codex's queued question (its prompt refuses
        // then). The agent's status alone (working, unknown) and a screen
        // the reader does not recognise never turn it off: the delivery
        // reads the screen just before it writes and refuses what it cannot
        // see is safe (`check_screen_for_prompt`).
        // A queued question (Codex 0.172) waits above the box while the
        // agent keeps working: a message and Stop stay possible.
        let queued = dialog.is_some_and(|d| d.opens_with.is_some());
        // Herdr reports Codex `blocked` while its queued question shows.
        let status = t.status.as_ref().map(|s| input_status(s, queued));
        // The `blocked` the backend reported before Yahui's own answer made
        // its dialog go is that dialog's, while it stands and the reads show
        // the input box: no prompt the agent waits at.
        let answered = obs.is_some_and(|o| o.answered_under(t.status.as_ref()));
        use yahui_agents::screen::InputBox;
        let block = match screen {
            _ if signed_out => Some(UnavailableReason::SignedOut),
            Some(ScreenState::Dialog { dialog }) if dialog.opens_with.is_some() => (dialog.input_below == Some(InputBox::Draft)).then_some(UnavailableReason::DraftPresent),
            Some(ScreenState::Dialog { .. }) => Some(UnavailableReason::RequestPending),
            Some(ScreenState::Menu { .. }) => Some(UnavailableReason::MenuOpen),
            Some(ScreenState::Input { input: InputBox::Draft }) => Some(UnavailableReason::DraftPresent),
            Some(ScreenState::NoSession { .. }) => Some(UnavailableReason::SessionUnclear),
            _ if status == Some("blocked") && !answered => Some(UnavailableReason::AtTerminalPrompt),
            _ => None,
        };
        match block {
            Some(r) => {
                caps.unavailable.insert(PROMPT_SUBMIT.into(), r);
            }
            None => caps.available.push(PROMPT_SUBMIT.into()),
        }
        // Stop goes by the status: the agent's stop key while it works.
        match status {
            Some("working") => caps.available.push(AGENT_INTERRUPT.into()),
            Some(st) if st == "idle" || st == "done" || st == "blocked" => {
                let r = if st == "blocked" { UnavailableReason::AtTerminalPrompt } else { UnavailableReason::NotWorking };
                caps.unavailable.insert(AGENT_INTERRUPT.into(), r);
            }
            _ => {
                caps.unavailable.insert(AGENT_INTERRUPT.into(), UnavailableReason::StatusUnknown);
            }
        }
        caps
    }

    /// Registers the `children` a reader found as conversations.
    fn register_children(&self, parent_id: &ConversationId, agent: &'static AgentDef, session: &str, r: &mut Reader, children: &[Child]) {
        if children.len() == r.children.len() {
            return;
        }
        let mut new = Vec::new();
        for ch in children {
            if r.children.contains(&ch.key) {
                continue;
            }
            r.children.insert(ch.key.clone());
            let id = self.conversation_id(agent, session, Some(&ch.key));
            if let Some(by) = &ch.launched_by {
                r.launched.entry(by.clone()).or_insert_with(|| id.clone());
            }
            new.push((id, ch));
        }
        let mut inner = self.inner.lock().unwrap();
        for (id, ch) in new {
            inner.convs.entry(id).or_insert(Conv {
                agent,
                session_id: ch.key.clone(),
                path: Some(ch.path.clone()),
                parent: Some(ParentLink { conversation_id: parent_id.clone(), task_id: ch.task_id.clone() }),
                terminal: None,
                binding: None,
                reader: None,
                turn_runs: false,
                signed_out: false,
            });
        }
    }

    /// The working directory of a conversation known on this machine, for
    /// relative file links in it (`files.resolve`): its terminal's cwd, else
    /// the cwd its session file records (when a reader is open). `Err`:
    /// the conversation is not known.
    pub fn conversation_cwd(&self, id: &ConversationId) -> Result<Option<String>, ApiError> {
        let (terminal, reader) = {
            let inner = self.inner.lock().unwrap();
            let Some(c) = inner.convs.get(id) else {
                return Err(self.not_known(&inner, id));
            };
            (c.terminal.clone(), c.reader.clone())
        };
        if let Some(cwd) = terminal
            .and_then(|t| self.engine.terminal(t.as_str()))
            .and_then(|t| t.cwd)
        {
            return Ok(Some(cwd));
        }
        Ok(reader.and_then(|r| {
            let r = r.try_lock().ok()?;
            r.follower.as_ref()?.projection().info().cwd.clone()
        }))
    }

    fn reader_for(&self, id: &ConversationId) -> Result<Arc<Mutex<Reader>>, ApiError> {
        self.reader_for_watch(id, false)
    }

    /// The conversation's reader, started when there is none. Starting one
    /// past [`AgentConfig::max_readers`] releases the least recently used
    /// reader nobody watches, else one only preload watches watch (those
    /// watches end, reason `evicted`); never for a `preload` watch, which is
    /// refused `resource_limit` instead.
    fn reader_for_watch(&self, id: &ConversationId, preload: bool) -> Result<Arc<Mutex<Reader>>, ApiError> {
        let mut inner = self.inner.lock().unwrap();
        if !inner.convs.contains_key(id) {
            return Err(self.not_known(&inner, id));
        }
        if let Some(r) = inner.convs.get(id).and_then(|c| c.reader.clone()) {
            return Ok(r);
        }
        let readers = inner.convs.values().filter(|c| c.reader.is_some()).count();
        let mut republish = false;
        if readers >= self.cfg.max_readers {
            // Evict the least recently used reader nobody watches, else one
            // only preloads watch.
            let victim = inner
                .convs
                .iter()
                .filter(|_| !preload)
                .filter_map(|(k, c)| {
                    // try_lock: a reader being advanced holds its lock
                    // and then takes this one.
                    let r = c.reader.as_ref()?;
                    let r = r.try_lock().ok()?;
                    let open: Vec<&Viewer> = r.watches.iter().filter(|(w, _)| !w.is_closed()).map(|(_, v)| v).collect();
                    open.iter().all(|v| v.preload).then_some((!open.is_empty(), r.last_used, k.clone()))
                })
                .min()
                .map(|(_, _, k)| k);
            match victim {
                Some(k) => {
                    if let Some(r) = inner.convs.get(&k).and_then(|c| c.reader.as_ref()) {
                        if let Ok(mut r) = r.try_lock() {
                            for (w, _) in &r.watches {
                                w.close_with_reason("evicted");
                            }
                            r.watches.clear();
                        }
                        debug!(conversation = %k, "reader released for another watch");
                    }
                    if let Some(c) = inner.convs.get_mut(&k) {
                        republish = c.close_reader();
                    }
                }
                None => {
                    let mut d = serde_json::Map::new();
                    d.insert("max_conversations".into(), self.cfg.max_readers.into());
                    return Err(api(ApiErrorCode::ResourceLimit, "too many watched conversations on this machine", Retry::UserAction).with_details(d));
                }
            }
        }
        // Each reader of the conversation starts its own generation, so
        // revisions never go back within one (docs/03-agents/03.03 §8.3).
        let starts = inner.reader_starts.entry(id.clone()).or_insert(0);
        *starts += 1;
        let base = match *starts {
            1 => gen_base(id),
            n => format!("{}r{}", gen_base(id), n - 1),
        };
        let c = inner.convs.get_mut(id).expect("checked");
        let r = Arc::new(Mutex::new(Reader {
            follower: c.path.as_ref().map(|p| agents::follower(c.agent, p, &c.session_id, base.clone())),
            base,
            watches: Vec::new(),
            surface: None,
            revision: 0,
            header: None,
            live: None,
            capabilities: Capabilities::default(),
            children: Default::default(),
            launched: HashMap::new(),
            child_work: ChildWork::default(),
            built: None,
            status_seen_at: String::new(),
            #[cfg(test)]
            live_builds: 0,
            last_used: Instant::now(),
        }));
        c.reader = Some(r.clone());
        // Outside the service lock: the engine calls the decorator under
        // its own lock.
        drop(inner);
        if republish {
            self.engine.republish();
        }
        Ok(r)
    }

    /// Brings a reader up to date (blocking file reads). Returns the
    /// patch or reset to send, if any.
    fn advance(&self, id: &ConversationId, r: &mut Reader) -> Vec<Out> {
        let mut out = Vec::new();
        // A session file that did not exist may exist now.
        if r.follower.is_none() {
            let (agent, session, path) = {
                let inner = self.inner.lock().unwrap();
                let Some(c) = inner.convs.get(id) else { return out };
                (c.agent, c.session_id.clone(), c.path.clone())
            };
            let found = path.or_else(|| self.cfg.env.as_ref().and_then(|e| (agent.locate)(&session, e)));
            if let Some(p) = found {
                let mut inner = self.inner.lock().unwrap();
                if let Some(c) = inner.convs.get_mut(id) {
                    c.path = Some(p.clone());
                }
                let f = agents::follower(agent, &p, &session, r.base.clone());
                // The surface watches opened before the file was found hold
                // its surface view with nothing read: what is read now
                // reaches them as a surface patch from there.
                if r.watches.iter().any(|(_, v)| v.surface) {
                    r.surface = Some(Surface::new(f.projection(), None));
                }
                r.follower = Some(f);
            }
        }
        // The thread's name as the agent's background server gives it, over
        // the records' (applied before every read: a reset reads the
        // records anew); while there is no server path, the name it last
        // gave.
        let title = {
            let mut inner = self.inner.lock().unwrap();
            let named = inner.convs.get(id).and_then(|c| c.terminal.clone()).and_then(|t| self.server_thread(&inner, &t)).map(|f| f.name);
            match named {
                Some(n) => {
                    inner.titles.insert(id.clone(), n.clone());
                    Some(n)
                }
                None => inner.titles.get(id).cloned(),
            }
        };
        if let (Some(f), Some(title)) = (r.follower.as_mut(), title) {
            f.set_info(|i| i.title = title);
        }
        let mut changes = None;
        if let Some(f) = r.follower.as_mut() {
            match f.poll() {
                Ok(Update::Changes(c)) => changes = Some(c),
                Ok(Update::Nothing) => {}
                Ok(Update::Reset(reason)) => {
                    let gen = f.generation().to_owned();
                    out.push(Out { ty: AGENT_RESET, full: Payload { data: raw(&AgentReset { conversation_id: id.clone(), generation: gen, reason: reason.to_owned() }), view_only: None }, surface: None });
                    // Re-read now so the next watch sees the new generation.
                    let _ = f.poll();
                    r.header = None;
                    r.surface = None;
                    return out;
                }
                Err(e) => warn!(conversation = %id, error = %e, "session file read failed"),
            }
        }
        let snapshot = {
            let inner = self.inner.lock().unwrap();
            inner.convs.get(id).map(|c| {
                // What the process bound to this conversation wrote about
                // its work.
                let times = c.terminal.as_ref().and_then(|t| inner.bindings.get(t)).filter(|b| b.conversation.as_ref() == Some(id)).map(|b| b.times).unwrap_or_default();
                (
                    self.header(id, c, &r.follower.as_ref().map_or(format!("{}.0", r.base), |f| f.generation().to_owned())),
                    c.agent,
                    c.session_id.clone(),
                    times,
                )
            })
        };
        let Some((header, agent, session, process)) = snapshot else { return out };
        // The first build after the reader started or reset: everything.
        let first = r.header.is_none();
        // Whether a record was read that changed what the live state is
        // built from: the conversation's, then its sub-agents'.
        let mut read = changes.is_some();
        // The children as read now, for every use below.
        let children = r.follower.as_ref().map(Follower::children).unwrap_or_default();
        // Which sub-agents' records are read changes only with the
        // conversation's tasks, its children and the process's times (the
        // last two compared once, here: the build below goes by them too).
        let work_kept = r.built.as_ref().is_some_and(|b| b.children == children && b.process == process);
        let due = first || read || !work_kept;
        if let Some(f) = r.follower.as_ref().filter(|_| due) {
            read |= r.child_work.open(agent, &f.projection().facts().tasks, &children, process);
        }
        read |= r.child_work.read();
        // The main session's own turn still running by the record: kept for
        // the published terminal (republished when it changes).
        let turn_runs = main_turn_runs(r.follower.as_ref(), process.started_at);
        let signed_out = r.follower.as_ref().is_some_and(|f| f.projection().facts().auth.is_some());
        let read_title = r.follower.as_ref().map(|f| f.projection().info().title.clone());
        let republish = {
            let mut inner = self.inner.lock().unwrap();
            let Inner { convs, record_titles, .. } = &mut *inner;
            match convs.get_mut(id) {
                Some(c) => {
                    c.signed_out = signed_out;
                    let mut changed = c.turn_runs != turn_runs;
                    c.turn_runs = turn_runs;
                    // While it is read, the reader's title is the catalog's
                    // (`Terminal.conversation_title`).
                    if let Some(title) = read_title {
                        let held = record_titles.entry(id.clone()).or_default();
                        changed |= held.title != title;
                        held.title = title;
                    }
                    changed && c.terminal.is_some()
                }
                None => false,
            }
        };
        if republish {
            self.engine.republish();
        }
        self.register_children(id, agent, &session, r, &children);
        // The terminal and its runtime are read with the service lock
        // released (lock order: the engine calls the decorator under its
        // own lock).
        let terminal = header.terminal_id.as_ref().and_then(|t| self.engine.terminal(t.as_str()));
        let located = header.terminal_id.as_ref().and_then(|t| self.engine.locate(IdKind::Terminal, t.as_str()));
        let (rt, native) = match located {
            Some((rt, n)) => (Some(rt), Some(n)),
            None => (None, None),
        };
        let mut header = header;
        header.agent.version = r.follower.as_ref().and_then(|f| f.projection().facts().agent_version.clone());
        // What tells the status line's parts apart (read before the lock).
        let recorded = r.follower.as_ref().and_then(|f| f.projection().info().setting(&SettingCategory::Model).map(|s| s.value.clone()));
        let known = if agent.status_line.is_some() { self.known_for(agent, recorded) } else { Default::default() };
        let state = terminal.as_ref().and_then(|t| t.status.as_ref()).map(|s| s.state.clone());
        let (caps, obs, shown, held, asked, lapsed, forgot) = {
            let mut inner = self.inner.lock().unwrap();
            // The prompts Yahui delivered there that the record does not
            // show yet (those it shows are let go).
            let delivered: Vec<DeliveredPrompt> = match (header.terminal_id.as_ref().and_then(|t| inner.delivered.get_mut(t)), r.follower.as_ref()) {
                (Some(ds), Some(f)) => {
                    let_go_recorded(f.projection(), ds);
                    ds.iter().map(|d| d.prompt.clone()).collect()
                }
                _ => Vec::new(),
            };
            // A form read before the record had its call is checked again
            // with the record read now (the terminal's own conversation,
            // as a read checks it: not a sub-agent's).
            let own = inner.convs.get(id).is_some_and(|c| c.parent.is_none());
            // Codex's queued questions known to have left its queue.
            let gone: Vec<QuestionId> = match (header.terminal_id.as_ref().and_then(|t| inner.queues.get(t)), r.follower.as_ref()) {
                (Some(s), Some(f)) => s.gone(f.projection()).to_vec(),
                _ => Vec::new(),
            };
            if let Some(o) = header.terminal_id.as_ref().filter(|_| own).and_then(|t| inner.screens.get_mut(t)) {
                screen::recheck(&mut o.state, r.follower.as_ref().map(|f| f.projection()), &gone);
                screen::renew_request(o, header.binding.as_ref());
            }
            // A dismissal of lapsed questions is forgotten once a later turn
            // is current.
            let forgot = match (inner.dismissed.get(id), r.follower.as_ref()) {
                (Some(turn), Some(f)) => screen::dismissal_stale(turn, f.projection()),
                _ => false,
            };
            if forgot {
                inner.dismissed.remove(id);
            }
            let gate = header.terminal_id.as_ref().and_then(|t| inner.gates.get(t));
            let obs = header.terminal_id.as_ref().and_then(|t| inner.screens.get(t)).cloned();
            let moved = header
                .terminal_id
                .as_ref()
                .and_then(|t| inner.bindings.get(t))
                .filter(|b| b.conversation.as_ref() == Some(id))
                .and_then(|b| b.moved.clone());
            let unverified = header
                .terminal_id
                .as_ref()
                .and_then(|t| inner.bindings.get(t))
                .is_some_and(|b| b.conversation.as_ref() == Some(id) && !agents::proof_verified(b.reason));
            let shown: Vec<Setting> = match (native.as_ref().and_then(|n| inner.shown.get(n)), inner.convs.get(id)) {
                (Some(screen), Some(c)) => c.agent.shown_settings(screen, &known),
                _ => Vec::new(),
            };
            let held = match (inner.convs.get(id), native.as_ref().and_then(|n| inner.shown.get(n))) {
                (Some(c), Some(screen)) => screen_held(c.agent, screen, &delivered),
                _ => Vec::new(),
            };
            // The question only the record shows (03.03 §6): the terminal
            // waits at a prompt (`blocked`, its runtime live), the last read
            // under that status shows no dialog the reader knows, and the
            // bound process still holds this conversation (not moved) and
            // began the turn whose one open question call it is
            // (`turn_runs`: a call left open by an earlier process is not).
            let bound_here = header
                .terminal_id
                .as_ref()
                .and_then(|t| inner.bindings.get(t))
                .is_some_and(|b| b.token.is_some() && b.conversation.as_ref() == Some(id) && b.moved.is_none());
            // Not the `blocked` of a dialog Yahui's own answer made go
            // (`ScreenObs::answered`).
            let answered = obs.as_ref().is_some_and(|o| o.answered_under(terminal.as_ref().and_then(|t| t.status.as_ref())));
            let waits = state.as_deref() == Some("blocked") && !answered && rt.as_ref().is_some_and(|rt| rt.live);
            let unread = obs.as_ref().is_some_and(|o| (o.status == state || o.status.is_none()) && screen::no_known_dialog(&o.state));
            // Answered by a row's number where the agent's pickers take one
            // and the screen read shows the question's options as numbered
            // rows (no box drawn).
            let picks = inner.convs.get(id).is_some_and(|c| c.agent.picks_by_number) && obs.as_ref().is_some_and(|o| screen::pickable(&o.state));
            let shown_screen = native.as_ref().filter(|_| picks).and_then(|n| inner.shown.get(n)).cloned();
            let asked = match (&header.binding, r.follower.as_ref()) {
                (Some(token), Some(f)) if own && bound_here && turn_runs && waits && unread => screen::record_question(token.as_str(), f.projection(), shown_screen.as_deref()),
                _ => None,
            };
            // Codex's queued questions whose turn ended: by the record alone,
            // for the process that holds this conversation, unless the user
            // dismissed them; answered by a message, so `request.answer` is
            // offered with them.
            let lapsed = match (&header.binding, r.follower.as_ref()) {
                (Some(token), Some(f)) if own && bound_here => screen::lapsed_offered(token.as_str(), f.projection(), inner.dismissed.get(id), &gone),
                _ => None,
            };
            match inner.convs.get(id) {
                Some(c) => (
                    Self::capabilities_of(c, terminal.as_ref(), rt.as_ref(), gate, obs.as_ref(), moved, unverified, c.signed_out, asked.as_ref().or(lapsed.as_ref()).map(|q| q.unavailable.is_none())),
                    obs,
                    shown,
                    held,
                    asked,
                    lapsed,
                    forgot,
                ),
                None => return out,
            }
        };
        if forgot {
            self.save_dismissed();
        }
        // One line when the question only the record shows comes or goes
        // (the screen read and the status behind it, no screen text).
        if asked.as_ref().map(|q| &q.id) != r.built.as_ref().and_then(|b| b.asked.as_ref()).map(|q| &q.id) {
            info!(
                terminal = header.terminal_id.as_ref().map_or("", |t| t.as_str()),
                conversation = %id,
                request = asked.as_ref().map_or("", |q| q.id.as_str()),
                screen = obs.as_ref().map_or("", |o| o.state.word()),
                why = obs.as_ref().map_or("", |o| o.state.why()),
                status = state.as_deref().unwrap_or(""),
                "question from the record (no dialog the reader knows)"
            );
        }
        // One line when why a message cannot be sent changes: the reason,
        // the screen read and the status behind it (no screen text), so a
        // report of the composer turned off can be settled from the log.
        let prompt = caps.unavailable.get(PROMPT_SUBMIT).copied();
        if prompt != r.capabilities.unavailable.get(PROMPT_SUBMIT).copied() {
            let status = terminal.as_ref().and_then(|t| t.status.as_ref());
            info!(
                terminal = header.terminal_id.as_ref().map_or("", |t| t.as_str()),
                conversation = %id,
                unavailable = prompt.map(|r| r.word()).unwrap_or_default(),
                screen = obs.as_ref().map_or("", |o| o.state.word()),
                why = obs.as_ref().map_or("", |o| o.state.why()),
                status = status.map_or("", |s| s.state.as_str()),
                status_reason = status.and_then(|s| s.reason.as_deref()).unwrap_or(""),
                "prompt.submit availability changed"
            );
        }
        let inputs = LiveInputs {
            status: terminal.map(|t| t.status),
            // A request exists while the screen shows its dialog, read
            // under the status the terminal has now.
            dialog: obs
                .filter(|o| o.status == state || o.status.is_none())
                .and_then(|o| Some((o.state.dialog()?.clone(), o.request?, o.deadline)))
                .map(|(d, (id, since), due)| (d, id, since, due)),
            asked,
            lapsed,
            shown,
            held,
            children,
            process,
        };
        // A poll that read nothing and finds every other input the same
        // builds nothing, and so publishes no live state.
        let built = if first || read || !work_kept || !r.built.as_ref().is_some_and(|b| b.same_besides_work(&inputs)) {
            if r.built.as_ref().is_none_or(|b| b.status != inputs.status) {
                r.status_seen_at = crate::time::now_rfc3339();
            }
            let live = Self::live_of(r, &inputs, turn_runs);
            r.built = Some(inputs);
            #[cfg(test)]
            {
                r.live_builds += 1;
            }
            Some(live)
        } else {
            None
        };
        if first {
            // First advance: the snapshot carries everything.
            r.header = Some(header);
            r.live = built.flatten();
            r.capabilities = caps;
            return out;
        }
        let mut patch = AgentPatch::new(id.clone(), header.generation.clone(), Revision::from(r.revision), Revision::from(r.revision + 1));
        let mut any = false;
        if r.header.as_ref() != Some(&header) {
            patch.conversation = Some(header.clone());
            r.header = Some(header);
            any = true;
        }
        if let Some(c) = changes {
            any |= !c.items.is_empty() || !c.turns.is_empty() || !c.removed_items.is_empty() || c.info.is_some();
            patch.items = c.items;
            self.annotate(id, &mut patch.items);
            patch.turns = c.turns;
            patch.removed_items = c.removed_items;
            patch.info = c.info;
        }
        if let Some(live) = built.filter(|l| *l != r.live) {
            patch.live = Some(live.clone());
            r.live = live;
            any = true;
        }
        if caps != r.capabilities {
            patch.capabilities = Some(caps.clone());
            r.capabilities = caps;
            any = true;
        }
        if any {
            r.revision += 1;
            // The same patch in the surface view (docs/03-agents/03.03 §8.1).
            let surface = match (r.surface.as_mut(), r.follower.as_ref()) {
                (Some(v), Some(f)) => {
                    let (mut items, removed) = v.update(f.projection(), r.live.as_ref(), &patch.items, &patch.removed_items);
                    self.annotate(id, &mut items);
                    let mut sp = patch.clone();
                    sp.items = items;
                    sp.removed_items = removed;
                    Some(Payload::of(&sp))
                }
                _ => None,
            };
            out.push(Out { ty: AGENT_PATCH, full: Payload::of(&patch), surface });
        }
        out
    }

    /// Brings the reader's surface view up to its projection.
    fn ensure_surface(r: &mut Reader) {
        let Some(f) = r.follower.as_ref() else { return };
        if !r.surface.as_ref().is_some_and(|s| s.is_current(f.projection())) {
            r.surface = Some(Surface::new(f.projection(), r.live.as_ref()));
        }
    }

    /// A page of the reader's timeline in `view`, before `before`.
    fn page_of(&self, id: &ConversationId, r: &mut Reader, view: TimelineView, before: Option<u64>, limit: usize) -> Page {
        let mut page = match view {
            TimelineView::Surface => {
                Self::ensure_surface(r);
                match (&r.surface, &r.follower) {
                    (Some(v), Some(f)) => v.page(f.projection(), before, limit),
                    _ => Page::default(),
                }
            }
            _ => r.follower.as_ref().map(|f| surface::full_page(f.projection(), before, limit)).unwrap_or_default(),
        };
        self.annotate(id, &mut page.items);
        page
    }

    /// `agent.watch`.
    /// `agent.watch`. `view_only`: the caller is a device that may only
    /// view; its capabilities say so (`view_only`).
    pub async fn watch(self: &Arc<Self>, p: AgentWatchParams, conn: Arc<Notify>, view_only: bool) -> Result<(AgentWatchResult, Arc<WatchQueue>), ApiError> {
        let reader = self.reader_for_watch(&p.conversation_id, p.preload)?;
        // The snapshot shows the requests as the screen shows them now.
        self.screen_for_snapshot(&p.conversation_id).await;
        let this = self.clone();
        let id = p.conversation_id.clone();
        let limit = p.limit.unwrap_or(PAGE_DEFAULT_ITEMS).clamp(1, PAGE_MAX_ITEMS) as usize;
        let watch_id = {
            let mut inner = self.inner.lock().unwrap();
            inner.next_watch += 1;
            WatchId::from(format!("aw{}", inner.next_watch))
        };
        let cache_epoch = self.engine.cache_epoch().to_owned();
        let queue_bytes = self.cfg.watch_queue_bytes;
        tokio::task::spawn_blocking(move || {
            let mut r = reader.lock().unwrap();
            r.last_used = Instant::now();
            // Pending changes go to the existing watches first, so the
            // snapshot and every queue agree on the revision.
            let outs = this.advance(&id, &mut r);
            deliver(&mut r.watches, outs);
            if r.header.is_none() {
                // A reset just happened: build the snapshot state again.
                let _ = this.advance(&id, &mut r);
            }
            let header = r.header.clone().expect("advanced");
            let Page { items, turns, has_more, first } = this.page_of(&id, &mut r, p.view, None, limit);
            let info = r.follower.as_ref().map(|f| f.projection().info().clone()).unwrap_or_default();
            // No record read yet (its file not found so far): `building`, so a client keeps showing
            // that it loads instead of an empty conversation; the items come as patches once it is read
            // (otherwise the iPhone showed an empty chat, the sub-agent sheet a blank gap).
            let index_state = if r.follower.is_some() { IndexState::Ready } else { IndexState::Building };
            let before = first.filter(|_| has_more).map(|pos| HistoryCursor::from(format!("{}:{pos}", header.generation)));
            let snapshot = ConversationSnapshot {
                conversation: header,
                revision: Revision::from(r.revision),
                info,
                live: r.live.clone(),
                capabilities: if view_only { r.capabilities.view_only() } else { r.capabilities.clone() },
                turns,
                items,
                page: PageInfo { before, has_more, index_state },
            };
            let q = Arc::new(WatchQueue::new(watch_id.clone(), cache_epoch.clone(), queue_bytes, conn));
            let viewer = Viewer { view_only, surface: p.view == TimelineView::Surface, preload: p.preload };
            r.watches.push((q.clone(), viewer));
            debug!(conversation = %id, watch = %watch_id, view_only, view = ?p.view, preload = p.preload, "agent watch");
            (AgentWatchResult { watch_id, cache_epoch, seq: 0.into(), snapshot }, q)
        })
        .await
        .map_err(|e| api(ApiErrorCode::ReaderUnavailable, e.to_string(), Retry::Safe))
    }

    /// `agent.history`.
    pub async fn history(self: &Arc<Self>, p: AgentHistoryParams) -> Result<AgentHistoryResult, ApiError> {
        let reader = self.reader_for(&p.conversation_id)?;
        let limit = p.limit.unwrap_or(PAGE_DEFAULT_ITEMS).clamp(1, PAGE_MAX_ITEMS) as usize;
        let this = self.clone();
        tokio::task::spawn_blocking(move || {
            let mut r = reader.lock().unwrap();
            let Some(f) = &r.follower else {
                return Err(api(ApiErrorCode::CursorInvalid, "the conversation has no history yet", Retry::AfterResync));
            };
            let gen = f.generation().to_owned();
            if p.generation != gen {
                return Err(api(ApiErrorCode::ResyncRequired, "the conversation's generation changed", Retry::AfterResync));
            }
            let pos = cursor_position(&gen, &p.before)?;
            let Page { items, turns, has_more, first } = this.page_of(&p.conversation_id, &mut r, p.view, Some(pos), limit);
            let before = first.filter(|_| has_more).map(|pos| HistoryCursor::from(format!("{gen}:{pos}")));
            Ok(AgentHistoryResult {
                generation: gen,
                turns,
                items,
                page: PageInfo { before, has_more, index_state: IndexState::Ready },
            })
        })
        .await
        .map_err(|e| api(ApiErrorCode::ReaderUnavailable, e.to_string(), Retry::Safe))?
    }

    /// `agent.items`: items by id, or the members of `work` runs, whole or
    /// as heads (docs/03-agents/03.03 §8.1). The caller checked that exactly
    /// one of `ids` and `runs` is given. Either list is paged from the end
    /// like history: a page ends at `limit` or about [`PAGE_MAX_BYTES`], and
    /// `page.before` names where the next one starts.
    pub async fn items(self: &Arc<Self>, p: AgentItemsParams) -> Result<AgentItemsResult, ApiError> {
        let reader = self.reader_for(&p.conversation_id)?;
        let this = self.clone();
        tokio::task::spawn_blocking(move || {
            let mut r = reader.lock().unwrap();
            r.last_used = Instant::now();
            let gen = match &r.follower {
                Some(f) => f.generation().to_owned(),
                None => format!("{}.0", r.base),
            };
            if p.generation != gen {
                return Err(api(ApiErrorCode::ResyncRequired, "the conversation's generation changed", Retry::AfterResync));
            }
            if r.follower.is_none() {
                return Ok(AgentItemsResult { generation: gen, items: vec![], page: PageInfo { before: None, has_more: false, index_state: IndexState::Building } });
            }
            let before = p.before.as_ref().map(|c| cursor_position(&gen, c)).transpose()?;
            let limit = p.limit.unwrap_or(PAGE_DEFAULT_ITEMS).clamp(1, PAGE_MAX_ITEMS) as usize;
            let list = if p.runs.is_empty() {
                let proj = r.follower.as_ref().expect("checked").projection();
                let mut list: Vec<(u64, ItemId)> = p.ids.iter().filter_map(|id| proj.position_of(id).map(|pos| (pos, id.clone()))).collect();
                list.sort();
                list.dedup();
                list
            } else {
                Self::ensure_surface(&mut r);
                r.surface.as_ref().map(|v| v.members(&p.runs)).unwrap_or_default()
            };
            let proj = r.follower.as_ref().expect("checked").projection();
            let (items, has_more, first) = surface::read_items(proj, &list, p.head, p.since.as_ref(), before, limit);
            let before = first.filter(|_| has_more).map(|pos| HistoryCursor::from(format!("{gen}:{pos}")));
            let mut result = AgentItemsResult { generation: gen, items, page: PageInfo { before, has_more, index_state: IndexState::Ready } };
            this.annotate(&p.conversation_id, &mut result.items);
            Ok(result)
        })
        .await
        .map_err(|e| api(ApiErrorCode::ReaderUnavailable, e.to_string(), Retry::Safe))?
    }

    /// `agent.reread`: reads the record again for a gap of the current
    /// generation. Recovered: the reader takes the new reading, its watches
    /// get `agent.reset` (reason `reread`) and are closed, as after any
    /// reset, so every client watches again. Otherwise nothing changes.
    pub async fn reread_record(self: &Arc<Self>, p: AgentRereadParams) -> Result<AgentRereadResult, ApiError> {
        let reader = self.reader_for(&p.conversation_id)?;
        tokio::task::spawn_blocking(move || {
            let mut r = reader.lock().unwrap();
            let Some(f) = r.follower.as_mut() else {
                return Ok(AgentRereadResult { outcome: RereadOutcome::NotRecovered, reason: Some(RereadReason::GapGone), generation: p.generation });
            };
            if p.generation != f.generation() {
                return Err(api(ApiErrorCode::ResyncRequired, "the conversation's generation changed", Retry::AfterResync));
            }
            let not = |reason, f: &yahui_agents::Follower| AgentRereadResult { outcome: RereadOutcome::NotRecovered, reason: Some(reason), generation: f.generation().to_owned() };
            match f.reread(&p.item_id) {
                Ok(yahui_agents::Reread::StillUnreadable) => Ok(not(RereadReason::StillUnreadable, f)),
                Ok(yahui_agents::Reread::GapGone) => Ok(not(RereadReason::GapGone, f)),
                Err(e) => {
                    warn!(conversation = %p.conversation_id, error = %e, "reread failed");
                    Ok(not(RereadReason::ReadFailed, f))
                }
                Ok(yahui_agents::Reread::Recovered) => {
                    let generation = f.generation().to_owned();
                    let reset = Out {
                        ty: AGENT_RESET,
                        full: Payload { data: raw(&AgentReset { conversation_id: p.conversation_id.clone(), generation: generation.clone(), reason: "reread".into() }), view_only: None },
                        surface: None,
                    };
                    r.header = None;
                    r.surface = None;
                    deliver(&mut r.watches, vec![reset]);
                    debug!(conversation = %p.conversation_id, %generation, "reread recovered a gap");
                    Ok(AgentRereadResult { outcome: RereadOutcome::Recovered, reason: None, generation })
                }
            }
        })
        .await
        .map_err(|e| api(ApiErrorCode::ReaderUnavailable, e.to_string(), Retry::Safe))?
    }

    /// `agent.content.read`.
    pub async fn read_content(self: &Arc<Self>, p: ContentReadParams) -> Result<ContentReadResult, ApiError> {
        use base64::Engine as _;
        let reader = self.reader_for(&p.conversation_id)?;
        tokio::task::spawn_blocking(move || {
            let mut r = reader.lock().unwrap();
            let f = r.follower.as_mut().ok_or_else(|| api(ApiErrorCode::ContentStale, "no such content", Retry::AfterResync))?;
            let max = p.max_bytes.clamp(1, CHUNK_MAX_BYTES);
            match f.read_content(p.content_id.as_str(), &p.version, p.offset, max) {
                Ok((data, size)) => Ok(ContentReadResult {
                    offset: p.offset.min(size),
                    next_offset: p.offset.min(size) + data.len() as u64,
                    eof: p.offset.min(size) + data.len() as u64 >= size,
                    size,
                    data_base64: base64::engine::general_purpose::STANDARD.encode(&data),
                }),
                Err(yahui_agents::ContentError::Stale) | Err(yahui_agents::ContentError::NotFound) => {
                    Err(api(ApiErrorCode::ContentStale, "the content is not current", Retry::AfterResync))
                }
                Err(yahui_agents::ContentError::Unreadable(e)) => Err(api(ApiErrorCode::TranscriptMissing, e, Retry::Safe)),
            }
        })
        .await
        .map_err(|e| api(ApiErrorCode::ReaderUnavailable, e.to_string(), Retry::Safe))?
    }

    // -----------------------------------------------------------------
    // Polling

    fn readers(&self) -> Vec<(ConversationId, Arc<Mutex<Reader>>)> {
        let inner = self.inner.lock().unwrap();
        inner.convs.iter().filter_map(|(k, c)| c.reader.clone().map(|r| (k.clone(), r))).collect()
    }


    /// Reads what is new for every watched conversation and sends patches;
    /// drops readers nobody watched for a while.
    pub async fn poll_tick(self: &Arc<Self>) {
        self.screen_tick().await;
        let this = self.clone();
        let _ = tokio::task::spawn_blocking(move || {
            for (id, reader) in this.readers() {
                let mut r = reader.lock().unwrap();
                r.watches.retain(|(w, _)| !w.is_closed());
                if !r.watches.iter().any(|(_, v)| v.surface) {
                    r.surface = None;
                }
                if r.watches.is_empty() {
                    if r.last_used.elapsed() > this.cfg.idle_reader {
                        drop(r);
                        let republish = this.inner.lock().unwrap().convs.get_mut(&id).is_some_and(Conv::close_reader);
                        if republish {
                            this.engine.republish();
                        }
                    }
                    continue;
                }
                r.last_used = Instant::now();
                let outs = this.advance(&id, &mut r);
                deliver(&mut r.watches, outs);
            }
        })
        .await;
    }
}


// ---------------------------------------------------------------------
// Intents (prompt, stop) and the write gate

/// A refusal: nothing was typed. `reason` goes to `error.details.reason`.
pub fn refusal(code: ApiErrorCode, reason: &str, msg: impl Into<String>) -> ApiError {
    let mut d = serde_json::Map::new();
    d.insert(REFUSAL_REASON.into(), serde_json::Value::String(reason.to_owned()));
    let retry = match code {
        ApiErrorCode::BindingChanged | ApiErrorCode::BindingUnavailable | ApiErrorCode::TargetStale => Retry::AfterResync,
        ApiErrorCode::RuntimeOffline | ApiErrorCode::InputBusy | ApiErrorCode::AgentBusy => Retry::UserAction,
        _ => Retry::Never,
    };
    ApiError::new(code, msg, retry).with_details(d)
}

fn unavailable(r: UnavailableReason, msg: &str) -> ApiError {
    let code = match r {
        UnavailableReason::Offline => ApiErrorCode::RuntimeOffline,
        UnavailableReason::AtTerminalPrompt => ApiErrorCode::AgentBlocked,
        UnavailableReason::InputBusy | UnavailableReason::OutcomeUnknown => ApiErrorCode::InputBusy,
        UnavailableReason::BindingChanged | UnavailableReason::SessionMoved | UnavailableReason::SessionUnclear => ApiErrorCode::BindingChanged,
        UnavailableReason::NotBound => ApiErrorCode::BindingUnavailable,
        UnavailableReason::NotSupported | UnavailableReason::ReadOnlyChild => ApiErrorCode::CommandNotSupported,
        _ => ApiErrorCode::CapabilityUnavailable,
    };
    refusal(code, &r.word(), msg)
}

/// A refusal of a message (`prompt.submit`, `launch.send`): it says it may
/// be sent anyway (`error.details.overridable`) when its reason is Yahui's
/// own reading of the screen or state ([`UnavailableReason::overridable`],
/// 03.03 §9 "Send anyway"). Only for refusals the source made itself before
/// anything was typed: never a backend's own refusal.
pub(crate) fn message_refusal(mut e: ApiError) -> ApiError {
    let reason = details_word(&e).and_then(|w| serde_json::from_value::<UnavailableReason>(serde_json::Value::String(w)).ok());
    if reason.is_some_and(|r| r.overridable()) {
        e.details.get_or_insert_with(Default::default).insert(REFUSAL_OVERRIDABLE.into(), true.into());
    }
    e
}

/// Whether a refusal says the message may be sent anyway.
pub(crate) fn may_send_anyway(e: &ApiError) -> bool {
    e.details.as_ref().and_then(|d| d.get(REFUSAL_OVERRIDABLE)).and_then(serde_json::Value::as_bool).unwrap_or(false)
}

/// A `screen_unknown` refusal with what the screen looked like
/// (`error.details.diagnosis`).
pub(crate) fn with_diagnosis(mut e: ApiError, d: Option<ScreenDiagnosis>) -> ApiError {
    if let Some(v) = d.and_then(|d| serde_json::to_value(d).ok()) {
        e.details.get_or_insert_with(Default::default).insert(REFUSAL_DIAGNOSIS.into(), v);
    }
    e
}

/// An admitted intent: the terminal's gate is held for `command`; the
/// caller delivers `input` once and then calls [`AgentService::finish`].
#[derive(Debug)]
pub struct Admitted {
    pub runtime_epoch: String,
    pub process: Option<ProcessKey>,
    pub terminal: TerminalId,
    pub session: String,
    pub native: String,
    /// What to type (a prompt or a stop); unused for an answer. After
    /// `images` it is the text and the submit key, or the submit key alone.
    pub input: AgentInput,
    /// Image paths pasted one by one before `input`
    /// ([`AgentService::deliver_prompt`]); empty for every agent without
    /// image pastes.
    pub images: Vec<String>,
    /// An answer: keys chosen by [`AgentService::answer`] after reading
    /// the screen.
    pub answer: Option<RequestAnswer>,
    pub reader: Option<yahui_agents::screen::Reader>,
    pub token: BindingToken,
    /// A setting change: confirmed after the typing
    /// ([`AgentService::confirm_setting`]).
    pub setting: Option<SettingSet>,
    pub conversation: ConversationId,
    pub def: AgentRef,
    /// Something is typed as a message (a prompt, a setting): delivered by
    /// [`AgentService::deliver_prompt`], which checks the screen first.
    pub message: bool,
    /// `agent.steer`: the steer key, pressed once.
    pub steer: bool,
    /// `agent.edit_queued`: the held message's text; the take-back key, then
    /// the clear keys ([`AgentService::take_back`]).
    pub edit: Option<String>,
    /// A prompt sent anyway (`force`, 03.03 §9 "Send anyway"): past the
    /// sign-in fact and the screen check's reasons that may be overridden,
    /// the text pasted and the submit key pressed.
    pub force: bool,
    /// `agent.verify_session`: `input` is the agent's session command;
    /// its panel is read by [`AgentService::verify_session`].
    pub verify: bool,
}

/// The bound agent's definition (not `Debug` itself).
#[derive(Clone, Copy)]
pub struct AgentRef(pub &'static AgentDef);

impl std::fmt::Debug for AgentRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0.kind)
    }
}

impl std::ops::Deref for AgentRef {
    type Target = AgentDef;
    fn deref(&self) -> &AgentDef {
        self.0
    }
}

/// How a delivery ended, for the gate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Delivered {
    /// Written, or refused before anything was written: the gate opens.
    Settled,
    /// It may have been written: the gate stays closed (cleaning).
    Unknown,
}

impl AgentService {
    /// Rebuilds the gates of terminals whose last send has an unresolved
    /// unknown outcome (from the journal, at start).
    pub fn restore_gates(&self, records: &[crate::journal::JournalRecord]) {
        let mut inner = self.inner.lock().unwrap();
        for r in records {
            if let Some(t) = &r.target.terminal_id {
                info!(terminal = %t, command = %r.command_id, "terminal held: an earlier send's outcome is unknown");
                inner.gates.insert(t.clone(), Gate::Cleaning(r.command_id.clone()));
            }
        }
    }

    /// Checks an intent against the conversation binding it names and the
    /// agent's state now, and takes the terminal's gate. Every check that
    /// fails refuses with nothing typed. The binding is proved again from
    /// the terminal's processes: the agent process must still be the bound
    /// one and still run the bound session.
    pub async fn admit(self: &Arc<Self>, command: &CommandId, p: &CommandSubmitParams, intent: &AgentIntent, caller: Option<&yahui_protocol::jsonrpc::Caller>) -> Result<Admitted, ApiError> {
        // The intent itself.
        let mut answer = None;
        let mut setting = None;
        let prompt = match intent {
            AgentIntent::Setting(x) => {
                setting = Some(x.clone());
                None
            }
            AgentIntent::Answer(a) => {
                answer = Some(a.clone());
                None
            }
            AgentIntent::Prompt(pr) => {
                if pr.attachments.len() > yahui_protocol::attachment::MAX_PER_MESSAGE {
                    let mut e = attachment_refusal(api(
                        ApiErrorCode::TooMany,
                        format!("a message takes at most {} attachments", yahui_protocol::attachment::MAX_PER_MESSAGE),
                        Retry::Never,
                    ));
                    if let Some(d) = e.details.as_mut() {
                        d.insert("max_count".into(), yahui_protocol::attachment::MAX_PER_MESSAGE.into());
                    }
                    return Err(e);
                }
                if pr.delivery.is_some() {
                    return Err(refusal(
                        invalid_input(),
                        &TextRefusal::DeliveryUnsupported.word(),
                        "a message goes where the agent puts typed input; delivery cannot be chosen",
                    ));
                }
                Some(pr.text.clone())
            }
            AgentIntent::Interrupt(_) | AgentIntent::Steer(_) | AgentIntent::EditQueued(_) | AgentIntent::VerifySession(_) => None,
        };
        let edit = match intent {
            AgentIntent::EditQueued(x) => Some(x.text.clone()),
            _ => None,
        };
        let is_answer = answer.is_some();
        let steer = matches!(intent, AgentIntent::Steer(_));
        let verify = matches!(intent, AgentIntent::VerifySession(_));
        // A prompt, which may be sent anyway (`force`); a setting is typed
        // the same way but never forced.
        let is_prompt = matches!(intent, AgentIntent::Prompt(_));
        let force = matches!(intent, AgentIntent::Prompt(pr) if pr.force);
        let terminal = p
            .target
            .terminal_id
            .clone()
            .ok_or_else(|| refusal(invalid_input(), "not_bound", "an agent intent targets a terminal_id"))?;
        if verify && !p.preconditions.extra.contains_key("conversation_id") && !p.preconditions.extra.contains_key("binding_token") {
            return self.admit_unbound_check(command, p, &terminal).await;
        }
        let pre = |k: &str| p.preconditions.extra.get(k).and_then(serde_json::Value::as_str).map(str::to_owned);
        let (Some(want_conv), Some(want_token)) = (pre("conversation_id"), pre("binding_token")) else {
            return Err(refusal(invalid_input(), "binding_changed", "conversation_id and binding_token preconditions are required"));
        };

        // The binding the intent names.
        let (def, process, session_id) = {
            let inner = self.inner.lock().unwrap();
            let Some(b) = inner.bindings.get(&terminal) else {
                return Err(unavailable(UnavailableReason::NotBound, "no agent process is bound to this terminal"));
            };
            let (Some(token), Some(conv), Some(process)) = (&b.token, &b.conversation, &b.process) else {
                return Err(unavailable(UnavailableReason::NotBound, "no agent process is bound to this terminal"));
            };
            if token.as_str() != want_token || conv.as_str() != want_conv {
                return Err(unavailable(UnavailableReason::BindingChanged, "the terminal is bound to another agent process or session now"));
            }
            let c = inner.convs.get(conv);
            if c.is_some_and(|c| c.parent.is_some()) {
                return Err(unavailable(UnavailableReason::ReadOnlyChild, "a sub-agent's conversation is read-only"));
            }
            if !agents::proof_verified(b.reason) && !matches!(intent, AgentIntent::Interrupt(_)) {
                return Err(unavailable(
                    UnavailableReason::SessionUnverified,
                    "this session was proved from the agent's own file, which does not show a switch to another session in time; nothing is typed from here",
                ));
            }
            (b.agent, process.clone(), c.map(|c| c.session_id.clone()).unwrap_or_default())
        };
        let Some(input_def) = def.input else {
            return Err(unavailable(UnavailableReason::NotSupported, "Yahui cannot type into this agent"));
        };
        let steer_key = input_def.steer_key.filter(|_| def.queue.is_some() && def.screen.is_some());
        if steer && steer_key.is_none() {
            return Err(unavailable(UnavailableReason::NotSupported, "this agent has no gesture that sends a held message sooner"));
        }
        let take_back_key = input_def.take_back_key.filter(|_| def.queue.is_some() && def.screen.is_some() && !input_def.clear_keys.is_empty());
        if edit.is_some() && take_back_key.is_none() {
            return Err(unavailable(UnavailableReason::NotSupported, "this agent has no gesture that takes a held message back"));
        }
        if is_answer && def.screen.is_none() {
            return Err(unavailable(UnavailableReason::NotSupported, "Yahui cannot read this agent's dialogs"));
        }
        // The session check: the agent's own command, typed as written.
        let verify_input = match def.session_check.filter(|_| verify && def.screen.is_some()) {
            Some(check) => Some(AgentInput::Prompt {
                text: yahui_agents::input::prepare_picker_command(input_def, check.command)
                    .map_err(|r| refusal(invalid_input(), &r.word(), "the session command cannot be typed"))?,
                submit_key: input_def.submit_key,
            }),
            None if verify => return Err(unavailable(UnavailableReason::NotSupported, "Yahui cannot ask this agent for its session")),
            None => None,
        };
        // A setting is typed as the agent's own session-scoped command, for
        // a value the agent's choices list, or as the command that opens
        // its picker.
        let setting_input = match &setting {
            Some(x) => Some(self.setting_input(def, x, &ConversationId::from(want_conv.clone())).await?),
            None => None,
        };
        let prompt = match &setting_input {
            Some(AgentInput::Prompt { text, .. }) => Some(text.clone()),
            _ => prompt,
        };
        // Attachments: this device's, for this binding, finished; their
        // paths go into the text in the agent's own syntax.
        let ids = match intent {
            AgentIntent::Prompt(pr) => pr.attachments.clone(),
            _ => Vec::new(),
        };
        let mut sent_attachments = None;
        let mut images = Vec::new();
        let mut submit_only = false;
        let prompt = match (prompt, ids.is_empty()) {
            (Some(text), false) => {
                let Some(adef) = input_def.attachments else {
                    return Err(attachment_refusal(api(ApiErrorCode::NotSupported, "this agent cannot take attachments", Retry::Never)));
                };
                let Some(store) = self.attachments.clone() else {
                    return Err(attachment_refusal(api(ApiErrorCode::NotSupported, "this machine has no attachment store", Retry::Never)));
                };
                let target = yahui_protocol::attachment::AttachmentTarget {
                    terminal_id: terminal.clone(),
                    conversation_id: ConversationId::from(want_conv.clone()),
                    binding_token: BindingToken::from(want_token.clone()),
                };
                let device = crate::attachment::device_of(caller);
                // Images go as pastes of their own only where the agent's
                // TUI attaches them and the runtime can paste without
                // submitting; elsewhere they stay paths in the text.
                let pastes = !adef.image_pastes.is_empty()
                    && self
                        .engine
                        .locate(IdKind::Terminal, terminal.as_str())
                        .is_some_and(|(rt, _)| {
                            rt.capabilities.iter().any(|k| k == AGENT_PASTE_CAPABILITY)
                        });
                let (list, heads, sizes) = tokio::task::spawn_blocking(move || {
                    store.resolve(&device, &target, &ids).map(|list| {
                        let heads: Vec<Vec<u8>> = if pastes {
                            list.iter().map(|a| file_head(&a.path)).collect()
                        } else {
                            Vec::new()
                        };
                        let sizes = image_sizes(&list);
                        (list, heads, sizes)
                    })
                })
                .await
                .map_err(|e| api(ApiErrorCode::ReaderUnavailable, e.to_string(), Retry::Safe))?
                .map_err(attachment_refusal)?;
                let types: Vec<String> = adef.mime_types.iter().map(|m| (*m).to_owned()).collect();
                if let Some(a) = list.iter().find(|a| !yahui_protocol::attachment::mime_allowed(&types, a.mime.as_deref())) {
                    let mut e = attachment_refusal(api(ApiErrorCode::NotSupported, format!("this agent does not take {}", a.mime.as_deref().unwrap_or("this file type")), Retry::Never));
                    if let Some(d) = e.details.as_mut() {
                        d.insert("attachment_id".into(), a.attachment_id.to_string().into());
                    }
                    return Err(e);
                }
                let (pasted, rest): (Vec<_>, Vec<_>) =
                    list.into_iter().enumerate().partition(|(i, a)| {
                        heads
                            .get(*i)
                            .is_some_and(|h| yahui_agents::input::pastes_as_image(adef, &a.path, h))
                    });
                let pasted: Vec<_> = pasted.into_iter().map(|(_, a)| a).collect();
                let rest: Vec<_> = rest.into_iter().map(|(_, a)| a).collect();
                let paths: Vec<String> = rest.iter().map(|a| a.path.clone()).collect();
                let (full, suffix) = yahui_agents::input::compose_attachments(input_def, &text, &paths);
                images = pasted.iter().map(|a| a.path.clone()).collect();
                // Images and nothing else: the submit key alone follows them.
                submit_only = !pasted.is_empty() && full.trim().is_empty();
                sent_attachments = Some((normalised_prompt(&text), suffix, rest, pasted, sizes));
                Some(full)
            }
            (p, _) => p,
        };
        let input = match (&prompt, setting_input.or(verify_input)) {
            (_, Some(i)) => i,
            (Some(_), None) if submit_only => AgentInput::Key {
                key: input_def.submit_key,
            },
            (Some(text), None) => {
                let text = yahui_agents::input::prepare_prompt(input_def, text)
                    .map_err(|r| refusal(invalid_input(), &r.word(), "the text cannot be typed as a message"))?;
                AgentInput::Prompt { text, submit_key: input_def.submit_key }
            }
            (None, None) => AgentInput::Key {
                key: steer_key.filter(|_| steer).or(take_back_key.filter(|_| edit.is_some())).unwrap_or(input_def.stop_key),
            },
        };

        // The runtime and the agent's state now.
        let (rt, native) = self
            .engine
            .locate(IdKind::Terminal, terminal.as_str())
            .ok_or_else(|| unavailable(UnavailableReason::NotBound, "the terminal is gone"))?;
        if let Some(e) = &p.preconditions.runtime_epoch {
            if *e != rt.epoch {
                return Err(unavailable(UnavailableReason::BindingChanged, "the runtime epoch changed"));
            }
        }
        if !rt.capabilities.iter().any(|k| k == AGENT_INPUT_CAPABILITY) {
            return Err(unavailable(UnavailableReason::NotSupported, "this runtime cannot type into a terminal"));
        }
        if !rt.live {
            return Err(unavailable(UnavailableReason::Offline, "the runtime is stale or unreachable"));
        }
        let t = self
            .engine
            .terminal(terminal.as_str())
            .ok_or_else(|| unavailable(UnavailableReason::NotBound, "the terminal is gone"))?;
        let state = t.status.as_ref().map(|s| s.state.clone());
        // Herdr reports Codex `blocked` while its queued question (0.172) shows; the agent keeps
        // working, so a stop goes as while it works.
        let (queued, signed_out) = {
            let inner = self.inner.lock().unwrap();
            let queued = inner.screens.get(&terminal).is_some_and(|o| matches!(&o.state, ScreenState::Dialog { dialog } if dialog.opens_with.is_some()));
            (queued, inner.convs.get(&ConversationId::from(want_conv.clone())).is_some_and(|c| c.signed_out))
        };
        let state = match state.as_deref() {
            Some("blocked") if queued => Some("working".to_owned()),
            _ => state,
        };
        if prompt.is_some() {
            // A message (a prompt, a setting): the agent needs a sign-in
            // (its records say so) → nothing is typed, as the capability
            // says (`signed_out`). Its screen is checked by the delivery.
            // A prompt sent anyway goes past it (the records may lag a
            // sign-in made in the terminal).
            if signed_out && !force {
                let e = unavailable(UnavailableReason::SignedOut, "the agent needs a sign-in; nothing is typed");
                return Err(if is_prompt { message_refusal(e) } else { e });
            }
        } else {
            // A session check goes whatever the status says: its screen
            // check (an empty input box) decides, before anything is typed.
            admit_key_by_status(state.as_deref(), is_answer || verify)?;
        }

        // The gate.
        let changed = {
            let mut inner = self.inner.lock().unwrap();
            match inner.gates.get(&terminal) {
                Some(Gate::Command(_)) => {
                    return Err(unavailable(UnavailableReason::InputBusy, "another send to this terminal is being delivered"));
                }
                Some(Gate::Cleaning(c)) => {
                    let mut e = unavailable(UnavailableReason::OutcomeUnknown, "an earlier send to this terminal has an unknown outcome; resolve it first");
                    if let Some(d) = e.details.as_mut() {
                        d.insert("command_id".into(), serde_json::Value::String(c.to_string()));
                    }
                    return Err(e);
                }
                None => {
                    inner.gates.insert(terminal.clone(), Gate::Command(command.clone()));
                    true
                }
            }
        };
        if changed {
            self.engine.republish();
        }

        // The binding proved again: same process, same session.
        let proof = self.prove(&rt, &native, def, &t).await;
        let unheld = self.inner.lock().unwrap().bindings.get(&terminal).is_some_and(|b| verify::unheld(b.reason));
        let same = matches!(&proof, Some(Resolution::Bound { process: pr, .. }) if *pr == process)
            || (unheld && matches!(&proof, Some(Resolution::NotStarted { process: pr }) if *pr == process));
        let checked = self.inner.lock().unwrap().checked.get(&terminal).cloned();
        let moved = proof.as_ref().map_or(Moved::No, |p| verify::moved_unless_checked(p, &session_id, checked.as_ref(), Instant::now()));
        // A session check is what tells the sessions apart: it needs the
        // same process only.
        if !same || (moved != Moved::No && !verify) {
            debug!(terminal = %terminal, ?proof, "intent refused: the bound process or session changed");
            self.finish(&terminal, command, Delivered::Settled);
            if same {
                // The same process in another session: it moved (`/new`, …),
                // or holds one Yahui cannot place.
                return Err(match moved {
                    Moved::Unclear(_) => unavailable(UnavailableReason::SessionUnclear, "the agent holds another session besides the one it started with; use the terminal"),
                    _ => unavailable(UnavailableReason::SessionMoved, "the agent moved to another session; the chat shows the session it started with"),
                });
            }
            return Err(unavailable(UnavailableReason::BindingChanged, "the agent process or its session changed"));
        }
        let token = BindingToken::from(want_token);
        // A message's screen check (nothing is typed into a draft, a dialog
        // or a menu) is made by the delivery, just before it writes
        // (`deliver_prompt`).
        // The steer key only where the screen shows a held message over an
        // input box (a dialog or menu could take the key).
        if steer || edit.is_some() {
            if let Err(e) = self.check_screen_for_steer(&terminal, &rt.session, &native, def, state.as_deref(), &token, edit.as_deref()).await {
                self.finish(&terminal, command, Delivered::Settled);
                return Err(e);
            }
        }
        let conversation = ConversationId::from(want_conv);
        if let Some((text, suffix, attachments, pasted, sizes)) = sent_attachments {
            self.remember_sent(&conversation, text, suffix, attachments, pasted, sizes);
        }
        Ok(Admitted {
            runtime_epoch: rt.epoch,
            process: Some(process),
            terminal,
            session: rt.session,
            native,
            input,
            images,
            answer,
            setting,
            conversation,
            def: AgentRef(def),
            reader: def.screen,
            token,
            message: prompt.is_some(),
            steer,
            edit,
            force,
            verify,
        })
    }

    /// The agent's proof from fresh process facts.
    async fn prove(&self, rt: &RuntimeView, native: &str, def: &'static AgentDef, t: &Terminal) -> Option<Resolution> {
        let env = self.cfg.env.clone()?;
        let backend: Arc<dyn Backend> = self.engine.backend().clone();
        let mut facts = tokio::time::timeout(Duration::from_secs(4), backend.terminal_process(&rt.session, native))
            .await
            .ok()
            .flatten()?;
        facts.agent.get_or_insert(t.agent.as_ref().map(|a| a.kind.clone()).unwrap_or_default());
        tokio::task::spawn_blocking(move || (def.resolve)(&facts, &env)).await.ok()
    }

    /// Releases the gate after a delivery (or a refusal after admission),
    /// or keeps it closed while the outcome is unknown.
    pub fn finish(&self, terminal: &TerminalId, command: &CommandId, how: Delivered) {
        let changed = {
            let mut inner = self.inner.lock().unwrap();
            let changed = match (inner.gates.get(terminal), how) {
                (Some(Gate::Command(c)), Delivered::Settled) if c == command => {
                    inner.gates.remove(terminal);
                    true
                }
                (Some(Gate::Command(c)), Delivered::Unknown) if c == command => {
                    inner.gates.insert(terminal.clone(), Gate::Cleaning(command.clone()));
                    true
                }
                _ => false,
            };
            // Yahui's write stays under way until the read after the
            // prompt (the agent may not have redrawn its box yet).
            if changed {
                if let Some(m) = inner.writes.get_mut(terminal) {
                    m.released();
                }
            }
            changed
        };
        if changed {
            self.engine.republish();
        }
    }

    /// The user resolved an unknown outcome: the terminal takes input again.
    pub fn resolved(&self, terminal: &TerminalId, command: &CommandId) {
        let changed = {
            let mut inner = self.inner.lock().unwrap();
            match inner.gates.get(terminal) {
                Some(Gate::Cleaning(c)) if c == command => {
                    inner.gates.remove(terminal);
                    true
                }
                _ => false,
            }
        };
        if changed {
            info!(terminal = %terminal, command = %command, "unknown outcome resolved; the terminal takes input again");
            self.engine.republish();
        }
    }

    /// Types an admitted message (a prompt, a setting) once, under the gate
    /// the admission took; nothing is retried.
    ///
    /// The last check comes as close to the write as the write allows: the
    /// screen is read here, just before anything is written (a draft, a
    /// dialog, a menu, or a screen not recognised refuses with nothing
    /// typed, whatever the status). Then the image pastes, if any, each
    /// followed by [`yahui_agents::input::PASTE_GAP`], and then:
    ///
    /// - where the backend names the agent, the text with the backend's
    ///   own prompt (Herdr's `agent.prompt`), whose check of a dialog comes
    ///   in the same step as its write: a dialog that opened since the read
    ///   refuses it with nothing written;
    /// - where it cannot (Codex's queued question, which Herdr reports
    ///   `blocked` while the box below takes a message, or an agent the
    ///   backend does not name), the text as a paste of its own, then the
    ///   screen read again ([`AgentService::check_before_submit`]), then
    ///   the submit key only if the screen still takes it. Otherwise the
    ///   key is not pressed: the text stays in the input box and the outcome
    ///   is `outcome_unknown` (`details.failed_step` `submit`, `typed`,
    ///   `reason`), so the gate holds until the user has looked at the
    ///   terminal and resolves it;
    /// - images alone: the same check, then their submit key.
    ///
    /// A prompt sent anyway (`force`, 03.03 §9 "Send anyway") goes past the
    /// screen check's reasons that may be overridden (a dialog Yahui reads
    /// or no session still refuse); over an overlay whose dismiss key the
    /// reader names (agy's feedback survey) that key is pressed first and
    /// the empty input box awaited ([`AgentService::dismiss_overlay`]). It
    /// skips the check before the submit
    /// key and the backend's own prompt: the image pastes, the text pasted
    /// and the submit key pressed with no read between them;
    /// on a runtime that cannot paste without submitting, the backend's
    /// ordinary input, whose own guards stand. A draft in the box is not
    /// cleared: the text is added to it.
    ///
    /// A refusal before the first write is returned as it is; any failure
    /// once something was written is `outcome_unknown` (the input box may
    /// hold the text or `[Image #n]` placeholders the user has to see).
    pub async fn deliver_prompt(self: &Arc<Self>, adm: &Admitted) -> Result<(), ApiError> {
        // A prompt held back on Yahui's own reading may be sent anyway (a
        // setting may not); with `force` only a reason that may not be
        // overridden still refuses (a dialog Yahui reads, no session).
        let fresh = match self.check_screen_for_prompt(adm).await {
            Ok(f) => f,
            Err(e) if adm.setting.is_some() => return Err(e),
            Err(e) => {
                let e = message_refusal(e);
                if !(adm.force && may_send_anyway(&e)) {
                    return Err(e);
                }
                debug!(terminal = %adm.terminal, reason = ?details_word(&e), "sent anyway past the screen check");
                // An overlay the reader names a dismiss key for (agy's
                // feedback survey: Skip) would take the paste: its key
                // first, then the empty input box awaited.
                if let Some(key) = self.dismiss_key(&adm.terminal) {
                    if adm.reader.is_none() {
                        return Err(unavailable(UnavailableReason::MenuOpen, "a menu is open over the agent's input box"));
                    }
                    self.dismiss_overlay(&screen::Bound(adm), key).await?;
                }
                None
            }
        };
        // From here until the gate is released, what a read sees in the
        // input box is Yahui's own text (`observe`).
        self.begin_write(&adm.terminal);
        let backend: Arc<dyn Backend> = self.engine.backend().clone();
        let named = self.engine.terminal(adm.terminal.as_str()).is_some_and(|t| named_by_backend(&t));
        let pastes = self
            .engine
            .locate(IdKind::Terminal, adm.terminal.as_str())
            .is_some_and(|(rt, _)| rt.capabilities.iter().any(|k| k == AGENT_PASTE_CAPABILITY));
        let queued = matches!(&fresh, Some(ScreenState::Dialog { dialog }) if dialog.opens_with.is_some());
        let total = adm.images.len();
        for (i, path) in adm.images.iter().enumerate() {
            let paste = AgentInput::Paste {
                text: yahui_agents::input::image_paste_text(path),
            };
            if let Err(e) = backend.agent_input(&adm.session, &adm.native, paste).await {
                if i == 0 && e.code != ApiErrorCode::OutcomeUnknown {
                    return Err(e);
                }
                return Err(after_pastes(e, i, total, true));
            }
            tokio::time::sleep(yahui_agents::input::PASTE_GAP).await;
        }
        // After a write: whatever failed, the box may hold what was written.
        let written = |e: ApiError| if total > 0 { after_pastes(e, total, total, false) } else { e };
        // The keystroke match (`agent_server_bind.rs`) around the call that
        // presses the submit key: the typed text names the thread.
        let typed = match &adm.input {
            AgentInput::Prompt { text, .. } => Some(text.as_str()),
            _ => None,
        };
        let submit = match &adm.input {
            AgentInput::Prompt { text, .. } if !pastes || (!adm.force && named && !queued) => {
                let watch = self.key_watch(&adm.terminal, text);
                let r = backend.agent_input(&adm.session, &adm.native, adm.input.clone()).await.map_err(written);
                self.keyed(watch);
                return r;
            }
            AgentInput::Prompt { text, submit_key } => {
                backend.agent_input(&adm.session, &adm.native, AgentInput::Paste { text: text.clone() }).await.map_err(written)?;
                tokio::time::sleep(yahui_agents::input::SUBMIT_GAP).await;
                *submit_key
            }
            // The images alone: their submit key.
            AgentInput::Key { key } => key,
            AgentInput::Paste { .. } | AgentInput::Text { .. } => unreachable!("a message is a prompt or a key"),
        };
        if !adm.force {
            self.check_before_submit(adm).await?;
        }
        let watch = typed.and_then(|t| self.key_watch(&adm.terminal, t));
        let r = backend.agent_input(&adm.session, &adm.native, AgentInput::Key { key: submit }).await;
        self.keyed(watch);
        r.map_err(|e| match e.code {
                _ if total > 0 => after_pastes(e, total, total, false),
                ApiErrorCode::OutcomeUnknown => e,
                // The text is in the box; the key was refused.
                _ => not_submitted(&e.message, details_word(&e)),
            })
    }
}

/// The reason word of a refusal, if it has one.
fn details_word(e: &ApiError) -> Option<String> {
    e.details.as_ref().and_then(|d| d.get(REFUSAL_REASON)).and_then(|v| v.as_str()).map(str::to_owned)
}

/// The text (or images) were pasted into the agent's input box and the
/// submit key was not pressed (`why`; `reason`: the reason word, if any):
/// nothing was submitted, the text waits in the box. `outcome_unknown`, so the gate
/// holds until the user resolves it (the next message would merge with
/// the text).
fn not_submitted(why: &str, reason: Option<String>) -> ApiError {
    let mut d = serde_json::Map::new();
    d.insert("failed_step".into(), "submit".into());
    d.insert("typed".into(), true.into());
    if let Some(r) = reason {
        d.insert(REFUSAL_REASON.into(), r.into());
    }
    ApiError::new(
        ApiErrorCode::OutcomeUnknown,
        format!("what was pasted into the agent's input box was not submitted ({why}): it waits in the box; check the terminal"),
        Retry::Never,
    )
    .with_details(d)
}

/// A delivery that failed after `pasted` of `total` image pastes were
/// written (`this_paste`: the failed step was another image paste, else
/// the text or the submit key): its outcome is unknown, whatever the
/// backend said about the failed step, because the input box holds what
/// was pasted.
fn after_pastes(e: ApiError, pasted: usize, total: usize, this_paste: bool) -> ApiError {
    let step = if this_paste {
        "an image paste"
    } else {
        "the text and submit key"
    };
    let mut d = serde_json::Map::new();
    d.insert("pasted_images".into(), pasted.into());
    d.insert("images".into(), total.into());
    d.insert(
        "failed_step".into(),
        if this_paste { "image_paste" } else { "submit" }.into(),
    );
    d.insert("cause".into(), e.code.to_string().into());
    ApiError::new(
        ApiErrorCode::OutcomeUnknown,
        format!(
            "{pasted} of {total} image(s) were pasted into the agent's input box, then {step} failed ({}): the message may not have been sent and the box may still hold [Image #n] placeholders; check the terminal",
            e.message
        ),
        Retry::Never,
    )
    .with_details(d)
}

/// The first bytes of a file (for [`yahui_agents::input::sniff_image`]);
/// empty when it cannot be read.
fn file_head(path: &str) -> Vec<u8> {
    use std::io::Read;
    let mut buf = vec![0u8; yahui_agents::input::SNIFF_BYTES];
    let Ok(f) = std::fs::File::open(path) else {
        return Vec::new();
    };
    let mut n = 0;
    let mut f = f.take(buf.len() as u64);
    while n < buf.len() {
        match f.read(&mut buf[n..]) {
            Ok(0) | Err(_) => break,
            Ok(k) => n += k,
        }
    }
    buf.truncate(n);
    buf
}

fn invalid_input() -> ApiErrorCode {
    ApiErrorCode::Unknown("invalid_input".into())
}

/// An attachment error as an intent refusal: its code is also the reason.
fn attachment_refusal(mut e: ApiError) -> ApiError {
    let word = e.code.to_string();
    e.details.get_or_insert_with(Default::default).insert(REFUSAL_REASON.into(), serde_json::Value::String(word));
    e
}

/// What the composer may attach for an agent.
fn attachment_policy(a: &yahui_agents::input::AttachmentDef) -> AttachmentPolicy {
    AttachmentPolicy {
        mime_types: a.mime_types.iter().map(|m| (*m).to_owned()).collect(),
        max_bytes: yahui_protocol::attachment::MAX_BYTES,
        max_count: yahui_protocol::attachment::MAX_PER_MESSAGE as u32,
    }
}

/// Whether an attachment shows as an image.
fn is_image(a: &yahui_protocol::attachment::AttachmentInfo) -> bool {
    a.mime.as_deref().is_some_and(|m| m.starts_with("image/"))
}

/// How many first bytes of an image attachment are read for its size: a
/// JPEG's frame header comes after its metadata segments (EXIF, ICC
/// profile, XMP: at most 64 KiB each, a few in a photo).
const IMAGE_HEAD_BYTES: u64 = 256 * 1024;

/// The pixel size of each image among `list`, from the header in its file's
/// first [`IMAGE_HEAD_BYTES`] (`yahui_agents::image`), read once when the
/// prompt is sent. An image whose header lies further on or does not read
/// has none.
fn image_sizes(list: &[yahui_protocol::attachment::AttachmentInfo]) -> HashMap<AttachmentId, (u32, u32)> {
    use std::io::Read;
    list.iter()
        .filter(|a| is_image(a))
        .filter_map(|a| {
            let mut head = Vec::new();
            std::fs::File::open(&a.path).ok()?.take(IMAGE_HEAD_BYTES).read_to_end(&mut head).ok()?;
            Some((a.attachment_id.clone(), yahui_agents::image::size(&head)?))
        })
        .collect()
}

impl SentAttachments {
    /// The block that shows one of its attachments in the user's message;
    /// an image's with its size.
    fn block(&self, a: &yahui_protocol::attachment::AttachmentInfo) -> Block {
        if is_image(a) {
            let size = self.sizes.get(&a.attachment_id);
            Block::Image(MediaBlock {
                content: None,
                mime: a.mime.clone(),
                name: Some(a.name.clone()),
                width: size.map(|s| s.0),
                height: size.map(|s| s.1),
                path: Some(a.path.clone()),
                size: Some(a.size),
                attachment_id: Some(a.attachment_id.clone()),
            })
        } else {
            Block::File(FileBlock {
                name: a.name.clone(),
                mime: a.mime.clone(),
                size: Some(a.size),
                content: None,
                path: Some(a.path.clone()),
                attachment_id: Some(a.attachment_id.clone()),
            })
        }
    }
}

impl AgentService {
    /// Whether `target` may get attachments now: the terminal is bound to
    /// that conversation with that token (not a sub-agent's), and its agent
    /// takes attachments of this type. The send checks all of it again.
    pub fn attachment_target(&self, target: &yahui_protocol::attachment::AttachmentTarget, mime: Option<&str>) -> Result<(), ApiError> {
        let def = {
            let inner = self.inner.lock().unwrap();
            let b = inner
                .bindings
                .get(&target.terminal_id)
                .filter(|b| b.token.as_ref() == Some(&target.binding_token) && b.conversation.as_ref() == Some(&target.conversation_id));
            let Some(b) = b else {
                return Err(api(ApiErrorCode::BindingChanged, "the terminal is not bound to this conversation with this token now", Retry::AfterResync));
            };
            if inner.convs.get(&target.conversation_id).is_some_and(|c| c.parent.is_some()) {
                return Err(api(ApiErrorCode::NotSupported, "a sub-agent's conversation is read-only", Retry::Never));
            }
            b.agent
        };
        let Some(a) = def.input.and_then(|i| i.attachments) else {
            return Err(api(ApiErrorCode::NotSupported, format!("{} cannot take attachments", def.name), Retry::Never));
        };
        let types: Vec<String> = a.mime_types.iter().map(|m| (*m).to_owned()).collect();
        if !yahui_protocol::attachment::mime_allowed(&types, mime) {
            return Err(api(ApiErrorCode::NotSupported, format!("{} does not take {}", def.name, mime.unwrap_or("this file type")), Retry::Never));
        }
        Ok(())
    }

    fn remember_sent(
        &self,
        conversation: &ConversationId,
        text: String,
        suffix: String,
        attachments: Vec<yahui_protocol::attachment::AttachmentInfo>,
        pasted: Vec<yahui_protocol::attachment::AttachmentInfo>,
        sizes: HashMap<AttachmentId, (u32, u32)>,
    ) {
        // A record written up to a minute before the send is not its echo.
        let after = crate::time::format_rfc3339(std::time::SystemTime::now() - Duration::from_secs(60));
        let mut sent = self.sent.lock().unwrap();
        let list = sent.entry(conversation.clone()).or_default();
        list.push(SentAttachments {
            text,
            suffix,
            attachments,
            pasted,
            sizes,
            after,
            at: Instant::now(),
            item: None,
        });
        if list.len() > SENT_MAX {
            list.remove(0);
        }
    }

    /// Forgets sends older than the attachments themselves live.
    fn prune_sent(&self) {
        let mut sent = self.sent.lock().unwrap();
        for list in sent.values_mut() {
            list.retain(|s| s.at.elapsed() < yahui_protocol::attachment::IDLE_EXPIRY);
        }
        sent.retain(|_, l| !l.is_empty());
    }

    /// Shows the agent's echo of a prompt with attachments as the user's
    /// text plus attachment blocks: a user message recorded after the send
    /// whose text ends with what that send appended (outer white space
    /// ignored) and, when images were pasted on their own, that carries as
    /// many images (after the `[Image #n]` placeholders its TUI put before
    /// the text); or one whose agent took image paths out of the text as
    /// images (`taken_images_echo`). A message that cannot be matched keeps
    /// what the agent recorded (paths as text, images without names).
    fn annotate(&self, conversation: &ConversationId, items: &mut [Item]) {
        let mut sent = self.sent.lock().unwrap();
        let Some(list) = sent.get_mut(conversation) else { return };
        for it in items.iter_mut() {
            let ItemBody::UserMessage(m) = &mut it.body else { continue };
            // Already shown with attachment blocks.
            if m.blocks.iter().any(|b| {
                matches!(b, Block::Image(x) if x.attachment_id.is_some())
                    || matches!(b, Block::File(x) if x.attachment_id.is_some())
            }) {
                continue;
            }
            let recent = |s: &SentAttachments| it.created_at.as_ref().is_none_or(|c| c.as_str() >= s.after.as_str());
            let i = list.iter().position(|s| s.item.as_ref() == Some(&it.id)).or_else(|| {
                list.iter().position(|s| s.item.is_none() && recent(s) && echo_blocks(&m.blocks, s).is_some())
            });
            let Some(i) = i else { continue };
            let s = &mut list[i];
            let Some(blocks) = echo_blocks(&m.blocks, s) else {
                continue;
            };
            s.item = Some(it.id.clone());
            m.blocks = blocks;
        }
    }
}

/// The blocks a recorded user message shows as the echo of send `s`, or
/// `None` when it is not that echo. The message is what the reader made:
/// an optional text block, then the images it recorded. With no image
/// pasted on its own, every attachment was a path in the text
/// (`paths_echo`, `taken_images_echo`). Images pasted on
/// their own are matched to the recorded ones by path (an agent that
/// records the path it was given), else in order (one that records a copy);
/// each is shown by its attachment block (id, name, size, an image's width
/// and height from its file), never by what the record carries.
fn echo_blocks(blocks: &[Block], s: &SentAttachments) -> Option<Vec<Block>> {
    if s.pasted.is_empty() {
        return paths_echo(blocks, s).or_else(|| taken_images_echo(blocks, s));
    }
    let (text, recorded) = match blocks {
        [Block::Text { body }, rest @ ..] => (body.text.clone()?, rest),
        rest => (String::new(), rest),
    };
    let paths: Vec<Option<&str>> = recorded
        .iter()
        .map(|b| match b {
            Block::Image(x) => Some(x.path.as_deref()),
            _ => None,
        })
        .collect::<Option<_>>()?;
    if paths.len() != s.pasted.len() {
        return None;
    }
    let (rest, placeholders) = yahui_agents::input::strip_image_placeholders(&text);
    if placeholders != 0 && placeholders != s.pasted.len() {
        return None;
    }
    let user = if s.suffix.trim().is_empty() {
        rest.trim()
    } else {
        yahui_agents::input::strip_attachments(rest, &s.suffix)?
    };
    // Which pasted image each recorded one is: the same path first, then
    // the next unused in paste order.
    let mut used = vec![false; s.pasted.len()];
    let mut order = vec![usize::MAX; paths.len()];
    for (k, p) in paths.iter().enumerate() {
        if let Some(j) = p.and_then(|p| {
            s.pasted
                .iter()
                .enumerate()
                .position(|(j, a)| !used[j] && a.path == p)
        }) {
            used[j] = true;
            order[k] = j;
        }
    }
    for o in order.iter_mut().filter(|o| **o == usize::MAX) {
        let j = used.iter().position(|u| !u)?;
        used[j] = true;
        *o = j;
    }
    let mut out = Vec::new();
    if !user.is_empty() {
        out.push(Block::text(user.to_owned()));
    }
    out.extend(order.iter().map(|&j| s.block(&s.pasted[j])));
    out.extend(s.attachments.iter().map(|a| s.block(a)));
    Some(out)
}

/// Paths only, left as text: the last text ends with what was appended.
fn paths_echo(blocks: &[Block], s: &SentAttachments) -> Option<Vec<Block>> {
    let Some(Block::Text { body }) = blocks.last() else {
        return None;
    };
    let user = yahui_agents::input::strip_attachments(body.text.as_deref()?, &s.suffix)?;
    let mut out = blocks[..blocks.len() - 1].to_vec();
    if !user.is_empty() {
        out.push(Block::text(user.to_owned()));
    }
    out.extend(s.attachments.iter().map(|a| s.block(a)));
    Some(out)
}

/// Paths in the text, some of which the agent took out as images (Claude
/// Code does so with an image path inside a paste of text). The message
/// holds text and at least one image, nothing
/// else. Its text, after as many `[Image #n]` placeholders as images (or
/// none), is the user's text, the lead-in and the paths the agent left
/// there in the order sent, white space collapsed (the agent rewrites the
/// white space around what it takes out). Every path missing from it is an
/// image's, and the record carries one image per such path. The message
/// then shows the user's text as sent and every attachment in the order
/// sent: the recorded images are those attachments, so they are counted,
/// not shown.
fn taken_images_echo(blocks: &[Block], s: &SentAttachments) -> Option<Vec<Block>> {
    let mut texts = Vec::new();
    let mut images = 0;
    for b in blocks {
        match b {
            Block::Text { body } => texts.push(body.text.as_deref()?),
            Block::Image(_) => images += 1,
            _ => return None,
        }
    }
    if images == 0 {
        return None;
    }
    let text = texts.join("\n");
    let (rest, placeholders) = yahui_agents::input::strip_image_placeholders(&text);
    if placeholders != 0 && placeholders != images {
        return None;
    }
    let squash = |t: &str| t.split_whitespace().collect::<Vec<_>>().join(" ");
    let rest = squash(rest);
    let head = squash(&format!("{} {}", s.text, yahui_protocol::attachment::ATTACHED_FILES_LEAD));
    let mut tail = rest.strip_prefix(head.as_str())?;
    // The paths in the order sent: one the text still shows was left as
    // text, one it does not was taken as an image.
    let mut taken = 0;
    for a in &s.attachments {
        let path = squash(&a.path);
        let left = tail
            .strip_prefix(' ')
            .and_then(|r| r.strip_prefix(path.as_str()))
            .filter(|r| r.is_empty() || r.starts_with(' '));
        match left {
            Some(r) => tail = r,
            None if a.mime.as_deref().is_some_and(|m| m.starts_with("image/")) => taken += 1,
            None => return None,
        }
    }
    if !tail.is_empty() || taken != images {
        return None;
    }
    let mut out = Vec::new();
    if !s.text.is_empty() {
        out.push(Block::text(s.text.clone()));
    }
    out.extend(s.attachments.iter().map(|a| s.block(a)));
    Some(out)
}

/// The position a history cursor of generation `gen` stands for.
fn cursor_position(gen: &str, c: &HistoryCursor) -> Result<u64, ApiError> {
    c.as_str()
        .strip_prefix(gen)
        .and_then(|s| s.strip_prefix(':'))
        .and_then(|s| s.parse::<u64>().ok())
        .ok_or_else(|| api(ApiErrorCode::CursorInvalid, "not a cursor of this conversation", Retry::Never))
}

/// The generation prefix of a conversation's first reader: stable for its
/// id, so it does not change when the session file appears after the watch
/// began.
fn gen_base(id: &ConversationId) -> String {
    yahui_agents::follower::short_hash(id.as_str().as_bytes())
}

/// The engine's view of the service (weak: the engine outlives nothing).
struct Decorator(std::sync::Weak<AgentService>);

impl TerminalDecorator for Decorator {
    fn decorate(&self, t: &mut Terminal) {
        if let Some(s) = self.0.upgrade() {
            s.decorate(t);
        }
    }
}

#[cfg(test)]
mod echo_tests {
    use super::*;
    use yahui_protocol::attachment::{AttachmentInfo, AttachmentKind};

    fn info(id: &str, name: &str, mime: &str) -> AttachmentInfo {
        AttachmentInfo {
            attachment_id: AttachmentId::from(id.to_owned()),
            kind: AttachmentKind::Upload,
            name: name.into(),
            size: 7,
            mime: Some(mime.into()),
            path: format!("/s/{id}/{name}"),
        }
    }

    fn recorded(path: &str) -> Block {
        Block::Image(MediaBlock {
            content: None,
            mime: None,
            name: None,
            width: None,
            height: None,
            path: Some(path.into()),
            size: None,
            attachment_id: None,
        })
    }

    fn sent(
        pasted: Vec<AttachmentInfo>,
        files: Vec<AttachmentInfo>,
        suffix: &str,
    ) -> SentAttachments {
        SentAttachments {
            text: String::new(),
            suffix: suffix.into(),
            sizes: image_sizes(&[pasted.as_slice(), files.as_slice()].concat()),
            attachments: files,
            pasted,
            after: String::new(),
            at: Instant::now(),
            item: None,
        }
    }

    fn ids(blocks: &[Block]) -> Vec<String> {
        blocks
            .iter()
            .map(|b| match b {
                Block::Text { body } => format!("text:{}", body.text.as_deref().unwrap_or("")),
                Block::Image(i) => format!("image:{}", i.attachment_id.as_ref().unwrap()),
                Block::File(f) => format!("file:{}", f.attachment_id.as_ref().unwrap()),
                other => format!("{other:?}"),
            })
            .collect()
    }

    #[test]
    fn pasted_images_match_by_path_then_order() {
        let (a, b) = (
            info("att_a", "a.png", "image/png"),
            info("att_b", "b.png", "image/png"),
        );
        let n = info("att_n", "n.txt", "text/plain");
        let s = sent(
            vec![a.clone(), b.clone()],
            vec![n.clone()],
            "\n\nAttached files:\n/s/att_n/n.txt",
        );
        // A copy of the first image, the second by its path: b is placed by
        // path, a takes the copy.
        let msg = vec![
            Block::text("[Image #1] [Image #2] look\n\nAttached files:\n/s/att_n/n.txt"),
            recorded(&b.path),
            recorded("/tmp/copy.png"),
        ];
        assert_eq!(
            ids(&echo_blocks(&msg, &s).unwrap()),
            ["text:look", "image:att_b", "image:att_a", "file:att_n"]
        );
        // No placeholders in the text (an agent that records none) is fine.
        let msg = vec![
            Block::text("look\n\nAttached files:\n/s/att_n/n.txt"),
            recorded("/x/1.png"),
            recorded("/x/2.png"),
        ];
        assert_eq!(
            ids(&echo_blocks(&msg, &s).unwrap()),
            ["text:look", "image:att_a", "image:att_b", "file:att_n"]
        );
        // Unmatched (today's fallback: the record as it is): another number
        // of images, another number of placeholders, the file path missing.
        assert!(echo_blocks(
            &[
                Block::text("[Image #1] look\n\nAttached files:\n/s/att_n/n.txt"),
                recorded("/x/1.png")
            ],
            &s
        )
        .is_none());
        assert!(echo_blocks(
            &[
                Block::text("[Image #1] look\n\nAttached files:\n/s/att_n/n.txt"),
                recorded("/x/1.png"),
                recorded("/x/2.png")
            ],
            &s
        )
        .is_none());
        assert!(echo_blocks(
            &[
                Block::text("look"),
                recorded("/x/1.png"),
                recorded("/x/2.png")
            ],
            &s
        )
        .is_none());
        // Images only: no text block, or the placeholders alone.
        let s = sent(vec![a.clone()], vec![], "");
        assert_eq!(
            ids(&echo_blocks(&[recorded("/x/1.png")], &s).unwrap()),
            ["image:att_a"]
        );
        assert_eq!(
            ids(&echo_blocks(&[Block::text("[Image #1]"), recorded("/x/1.png")], &s).unwrap()),
            ["image:att_a"]
        );
        assert!(echo_blocks(&[Block::text("[Image #1]")], &s).is_none());
        // Paths only, as before.
        let s = sent(vec![], vec![n.clone()], "\n\nAttached files:\n/s/att_n/n.txt");
        assert_eq!(
            ids(&echo_blocks(&[Block::text("hi\n\nAttached files:\n/s/att_n/n.txt")], &s).unwrap()),
            ["text:hi", "file:att_n"]
        );
        assert!(echo_blocks(&[Block::text("hi")], &s).is_none());
    }

    /// A prompt sent to Claude Code with `text` and `files` as paths (its
    /// input's syntax: no image is pasted on its own).
    fn sent_as_paths(text: &str, files: &[&AttachmentInfo]) -> SentAttachments {
        let def = agents::find("claude").unwrap().input.unwrap();
        let paths: Vec<String> = files.iter().map(|a| a.path.clone()).collect();
        let (_, suffix) = yahui_agents::input::compose_attachments(def, text, &paths);
        let attachments: Vec<AttachmentInfo> = files.iter().map(|a| (*a).clone()).collect();
        SentAttachments {
            text: normalised_prompt(text),
            suffix,
            sizes: image_sizes(&attachments),
            attachments,
            pasted: Vec::new(),
            after: String::new(),
            at: Instant::now(),
            item: None,
        }
    }

    /// The agent took image paths out of the text as images (Claude
    /// Code): `[Image #n]` before the text, the
    /// image paths gone, one line break for the blank line, one image per
    /// path taken.
    #[test]
    fn image_paths_the_agent_took_out_of_the_text_show_as_attachments() {
        let (a, b) = (info("att_a", "a.png", "image/png"), info("att_b", "b.png", "image/png"));
        let n = info("att_n", "n.txt", "text/plain");
        let img = || recorded("/x/1.png");
        let typed = "The page renders blank.\n\nIt worked yesterday.";

        // One image (the observed shape); the user's paragraphs kept or made
        // single. The text shown is the one sent.
        let s = sent_as_paths(typed, &[&a]);
        for t in ["[Image #3]The page renders blank.\n\nIt worked yesterday.\nAttached files:", "[Image #3]The page renders blank.\nIt worked yesterday.\nAttached files:"] {
            assert_eq!(ids(&echo_blocks(&[Block::text(t), img()], &s).unwrap()), [format!("text:{typed}"), "image:att_a".into()], "{t:?}");
        }
        // Several images (assumed: a placeholder each, before the text).
        let s = sent_as_paths("Compare them.", &[&a, &b]);
        for t in ["[Image #1][Image #2]Compare them.\nAttached files:", "[Image #1] [Image #2] Compare them.\nAttached files:"] {
            assert_eq!(ids(&echo_blocks(&[Block::text(t), img(), img()], &s).unwrap()), ["text:Compare them.", "image:att_a", "image:att_b"], "{t:?}");
        }
        // Images and another file (assumed: its path stays text); shown in
        // the order sent.
        let s = sent_as_paths("Compare them.", &[&a, &n, &b]);
        let t = Block::text("[Image #1][Image #2]Compare them.\nAttached files:\n/s/att_n/n.txt");
        assert_eq!(ids(&echo_blocks(&[t, img(), img()], &s).unwrap()), ["text:Compare them.", "image:att_a", "file:att_n", "image:att_b"]);
        // No text: the lead-in stays.
        let s = sent_as_paths("", &[&a]);
        assert_eq!(ids(&echo_blocks(&[Block::text("[Image #1]Attached files:"), img()], &s).unwrap()), ["image:att_a"]);

        // Not the echo: another text, another number of images or
        // placeholders, a file path gone that is no image, an image path
        // still in the text, a block that is neither text nor image.
        let s = sent_as_paths("Compare them.", &[&a, &n]);
        let echo = |t: &str, k: usize| echo_blocks(&std::iter::once(Block::text(t)).chain(std::iter::repeat_with(img).take(k)).collect::<Vec<_>>(), &s);
        assert!(echo("[Image #1]Compare these.\nAttached files:\n/s/att_n/n.txt", 1).is_none());
        assert!(echo("[Image #1][Image #2]Compare them.\nAttached files:\n/s/att_n/n.txt", 2).is_none());
        assert!(echo("[Image #1][Image #2]Compare them.\nAttached files:\n/s/att_n/n.txt", 1).is_none());
        assert!(echo("[Image #1]Compare them.\nAttached files:", 1).is_none());
        assert!(echo("[Image #1]Compare them.\nAttached files:\n/s/att_a/a.png\n/s/att_n/n.txt", 1).is_none());
        assert!(echo("[Image #1]Compare them.\nAttached files:\n/s/att_n/n.txt\nmore", 1).is_none());
        assert!(echo("Compare them.\nAttached files:\n/s/att_n/n.txt", 0).is_none());
        let doc = Block::File(FileBlock { name: "document".into(), mime: None, size: None, content: None, path: None, attachment_id: None });
        assert!(echo_blocks(&[Block::text("[Image #1]Compare them.\nAttached files:\n/s/att_n/n.txt"), img(), doc], &s).is_none());
    }

    /// The width and height of each image block, in order.
    fn image_sizes_of(blocks: &[Block]) -> Vec<Option<(u32, u32)>> {
        blocks
            .iter()
            .filter_map(|b| match b {
                Block::Image(i) => Some(i.width.zip(i.height)),
                _ => None,
            })
            .collect()
    }

    /// An image Yahui sent shows with the size its file's header states,
    /// however the agent recorded it: pasted on its own, taken out of the
    /// text, or left a path in the text. Images made in the test: a PNG,
    /// and a JPEG whose frame header comes after 128 KiB of metadata.
    #[test]
    fn an_image_yahui_sent_shows_with_the_size_its_file_states() {
        let dir = tempfile::tempdir().unwrap();
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        png.extend(3u32.to_be_bytes());
        png.extend(2u32.to_be_bytes());
        png.extend([8, 6, 0, 0, 0, 0, 0, 0, 0]);
        let mut jpeg = vec![0xff, 0xd8];
        for _ in 0..2 {
            jpeg.extend([0xff, 0xe2, 0xff, 0xff]);
            jpeg.extend(std::iter::repeat_n(0u8, 0xffff - 2));
        }
        jpeg.extend([0xff, 0xc0, 0x00, 0x11, 0x08, 0x01, 0x2c, 0x01, 0x90, 0x03]);
        jpeg.extend([0u8; 9]);
        let file = |name: &str, bytes: &[u8], mime: &str| {
            let path = dir.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            AttachmentInfo { path: path.to_string_lossy().into_owned(), ..info(&format!("att_{name}"), name, mime) }
        };
        let (a, j) = (file("a.png", &png, "image/png"), file("j.jpg", &jpeg, "image/jpeg"));
        let n = info("att_n", "n.txt", "text/plain");

        // Pasted on its own (the record holds a copy without a size).
        let s = sent(vec![a.clone()], vec![], "");
        assert_eq!(image_sizes_of(&echo_blocks(&[recorded("/x/1.png")], &s).unwrap()), [Some((3, 2))]);
        // Taken out of the text as an image.
        let s = sent_as_paths("Compare them.", &[&a, &n, &j]);
        let t = Block::text("[Image #1][Image #2]Compare them.\nAttached files:\n/s/att_n/n.txt");
        let echo = echo_blocks(&[t, recorded("/x/1.png"), recorded("/x/2.jpg")], &s).unwrap();
        assert_eq!(image_sizes_of(&echo), [Some((3, 2)), Some((400, 300))]);
        // Left a path in the text; an image whose file is gone has no size.
        let gone = info("att_g", "g.png", "image/png");
        let s = sent_as_paths("Look.", &[&j, &gone]);
        let echo = echo_blocks(&[Block::text(format!("Look.{}", s.suffix))], &s).unwrap();
        assert_eq!(image_sizes_of(&echo), [Some((400, 300)), None]);
    }

    /// Claude Code's records of a prompt with an image (invented text),
    /// read by the reader: the echo shows
    /// the text as sent and the attachment, and the outbox entry settles on
    /// it as an echo with attachment blocks.
    #[test]
    fn a_prompt_with_an_image_claude_code_recorded_shows_as_sent_and_settles() {
        use serde_json::{json, Value};
        const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";
        let typed = "The build fails on the second step.\n\nIt started after the update.";
        let shot = AttachmentInfo { path: "/Users/example/.yahui/attachments/att_1/shot.png".into(), ..info("att_1", "shot.png", "image/png") };
        let rec = |uuid: &str, extra: Value| {
            let mut v = json!({"uuid": uuid, "parentUuid": null, "isSidechain": false, "sessionId": "s1",
                "timestamp": "2026-01-01T00:00:01.000Z", "cwd": "/w", "version": "2.1.0", "userType": "external"});
            for (k, x) in extra.as_object().unwrap() {
                v[k] = x.clone();
            }
            v
        };
        let records = |text: &str| {
            [
                rec("u1", json!({"type": "user", "origin": {"kind": "human"}, "promptSource": "typed", "imagePasteIds": [4],
                    "message": {"role": "user", "content": [{"type": "text", "text": text},
                        {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": PNG}}]}})),
                rec("u1-m", json!({"type": "user", "isMeta": true,
                    "message": {"role": "user", "content": [{"type": "text", "text": format!("[Image: source: {}]", shot.path)}]}})),
            ]
        };
        let state = |f: Option<&yahui_agents::Follower>, items: Vec<Item>| {
            let turns = f.map(|f| f.projection().turns_in_order().into_iter().cloned().collect::<Vec<_>>()).unwrap_or_default();
            let s = json!({
                "conversation": {"id": "conv-c", "machine_id": "m", "agent": {"kind": "claude"}, "generation": "g1", "terminal_id": "term-1", "binding": "b"},
                "revision": "1",
                "info": {},
                "live": {"activity": {"state": "idle", "observed_at": "2026-01-01T00:00:00Z", "freshness": "live"}},
                "capabilities": {"available": ["prompt.submit"]},
                "turns": turns,
                "items": items,
                "page": {"has_more": false, "index_state": "ready"},
            });
            ConversationState::from_snapshot(serde_json::from_value(s).unwrap()).unwrap()
        };
        let body = format!("{}\nAttached files:", typed.replace("\n\n", "\n"));
        // Short: the text follows the placeholder. Long: the box collapsed
        // the paste, recorded in its tags.
        for text in [format!("[Image #4]{body}"), format!("[Image #4]\n\n<pasted_content id=\"9e2a\">\n{body}\n</pasted_content id=\"9e2a\">\n")] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("s1.jsonl");
            std::fs::write(&path, records(&text).iter().map(|v| format!("{v}\n")).collect::<String>()).unwrap();
            let f = yahui_agents::read_all(&path, yahui_agents::claude::factory).unwrap();
            let mut items: Vec<Item> = f.projection().items_in_order().into_iter().cloned().collect();
            let s = sent_as_paths(typed, &[&shot]);
            let mut shown = 0;
            for it in items.iter_mut() {
                if let ItemBody::UserMessage(m) = &mut it.body {
                    m.blocks = echo_blocks(&m.blocks, &s).expect("the echo of the send");
                    shown += 1;
                }
            }
            assert_eq!(shown, 1, "the companion is hidden");
            let ItemBody::UserMessage(m) = &items.iter().find(|i| i.id.as_str() == "u:u1").unwrap().body else { unreachable!() };
            assert_eq!(ids(&m.blocks), [format!("text:{typed}"), "image:att_1".into()], "{text:?}");

            let mut ob = Outbox::default();
            ob.track(CommandId::new("c1"), AgentIntent::Prompt(PromptSubmit { text: typed.into(), attachments: vec![shot.attachment_id.clone()], delivery: None, force: false }), &state(None, Vec::new()));
            let delivered: yahui_protocol::command::Command = serde_json::from_value(json!({
                "id": "c1", "kind": "prompt.submit", "state": "submitted",
                "created_at": "2026-01-01T00:00:00Z", "dispatch_deadline": "2026-01-01T00:00:00Z", "updated_at": "2026-01-01T00:00:00Z",
                "target": {"terminal_id": "term-1"}, "result": {}, "error": null
            }))
            .unwrap();
            ob.on_command(&delivered);
            ob.settle(&state(Some(&f), items));
            assert!(ob.get("c1").is_none(), "settled: {text:?}");
            assert_eq!(ob.shown("c1").map(|i| i.as_str()), Some("u:u1"));
        }
    }
}

#[cfg(test)]
mod input_status_tests {
    use super::*;

    fn status(state: &str) -> TerminalStatus {
        TerminalStatus { state: state.into(), reason: None, source: StatusSource::ProgramReported, observed_at: "2026-01-01T00:00:00Z".into(), extra: Default::default() }
    }

    #[test]
    fn only_codexs_queued_question_changes_the_status_for_input() {
        for st in ["idle", "done", "working", "blocked"] {
            assert_eq!(input_status(&status(st), false), st);
        }
        assert_eq!(input_status(&status("blocked"), true), "working");
    }
}

#[cfg(test)]
mod prompt_capability_tests {
    use super::*;
    use yahui_agents::screen::{claude, Screen};

    fn terminal(state: &str, reason: Option<&str>) -> Terminal {
        Terminal {
            id: "term-1".into(),
            runtime_id: "rt-1".into(),
            lifecycle: yahui_protocol::catalog::Lifecycle::Live,
            parent_terminal_id: None,
            cwd: None,
            title: None,
            name: None,
            status: Some(TerminalStatus { state: state.into(), reason: reason.map(str::to_owned), source: StatusSource::ProgramReported, observed_at: "2026-01-01T00:00:00Z".into(), extra: Default::default() }),
            agent: None,
            active_conversation_id: None,
            chat_binding: ChatBinding::unavailable(0.into(), "no_agent"),
            write_gate: WriteGate::Free,
            conversation_title: None,
            transcript_state: TranscriptState::Unsupported,
            capabilities: Vec::new(),
            busy: None,
            launch: None,
            muted: false,
            revision: 0.into(),
            extra: Default::default(),
        }
    }

    /// Claude Code's box holding `prompt` (an ANSI row), as the reader reads it.
    fn claude_screen(prompt: &str) -> ScreenState {
        let rule = "─".repeat(60);
        let raw = format!("⏺ Earlier answer.\n\n{rule}\n{prompt}\n{rule}\n  ⏵⏵ auto mode on (shift+tab to cycle)");
        claude::read(&Screen::from_ansi(&raw))
    }

    /// `prompt.submit` for a bound Claude Code terminal with `state` and
    /// `reason` as published and the screen read under that status.
    fn prompt(state: &str, reason: Option<&str>, screen: ScreenState) -> Result<(), UnavailableReason> {
        let c = Conv {
            agent: agents::find("claude").expect("claude"),
            session_id: "s1".into(),
            path: None,
            parent: None,
            terminal: Some("term-1".into()),
            binding: Some(BindingToken::from("bt_1")),
            reader: None,
            turn_runs: false,
            signed_out: false,
        };
        let rt = RuntimeView {
            runtime_id: "rt-1".into(),
            session: "main".into(),
            epoch: "e1".into(),
            live: true,
            capabilities: vec![AGENT_INPUT_CAPABILITY.into()],
            reverse: Default::default(),
        };
        let obs = ScreenObs { state: screen, status: Some(state.into()), at: Instant::now(), record_rev: 1, follow_ups: 0, request: None, deadline: None, answered: None };
        let caps = AgentService::capabilities_of(&c, Some(&terminal(state, reason)), Some(&rt), None, Some(&obs), None, false, false, None);
        match caps.unavailable.get(PROMPT_SUBMIT) {
            Some(r) => Err(*r),
            None => {
                assert!(caps.allows(PROMPT_SUBMIT));
                Ok(())
            }
        }
    }

    #[test]
    fn claude_prompt_suggestion_leaves_sending_on() {
        // A two-character suggestion: the cursor cell reversed on its first
        // letter, the other faint.
        let suggestion = claude_screen("❯\u{a0}\x1b[7mo\x1b[0m\x1b[2mk\x1b[0m");
        assert_eq!(suggestion.word(), "input_empty");
        assert_eq!(prompt("idle", None, suggestion.clone()), Ok(()));
        assert_eq!(prompt("working", None, suggestion), Ok(()));
        // Typed text still turns sending off.
        let typed = claude_screen("❯ ok");
        assert_eq!(prompt("idle", None, typed.clone()), Err(UnavailableReason::DraftPresent));
        assert_eq!(prompt("working", None, typed), Err(UnavailableReason::DraftPresent));
    }

    /// The agent's status alone (working, unknown, none) and a screen the reader does not recognise never turn Send off: the
    /// delivery's screen check just before the write decides. Before: an
    /// unknown status turned it off (`status_unknown`) unless the box was
    /// read; Stop still waits for a status.
    #[test]
    fn status_alone_never_turns_sending_off() {
        let empty = claude_screen("❯\u{a0}");
        assert_eq!(empty.word(), "input_empty");
        let unknown = ScreenState::Unknown { why: "no_input_box" };
        for st in ["unknown", "starting", "working", "idle", "done"] {
            assert_eq!(prompt(st, None, empty.clone()), Ok(()), "{st}");
            assert_eq!(prompt(st, None, unknown.clone()), Ok(()), "{st}");
        }
    }

    /// A known hard block in the terminal turns Send off whatever the
    /// status: a draft, a dialog (its request card), a menu. Before: while
    /// the agent worked only a dialog did, and a menu under an unknown
    /// status said `status_unknown`.
    #[test]
    fn a_known_draft_dialog_or_menu_turns_sending_off_whatever_the_status() {
        let fixture = |name: &str| {
            let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../yahui-agents/tests/fixtures/screens/claude").join(name);
            claude::read(&Screen::from_ansi(&std::fs::read_to_string(p).unwrap()))
        };
        let dialog = fixture("permission-bash.ansi");
        assert!(dialog.dialog().is_some(), "{}", dialog.word());
        let menu = ScreenState::Menu { menu: yahui_agents::screen::MenuKind::Slash, dismiss: None };
        for st in ["unknown", "working", "idle", "done"] {
            assert_eq!(prompt(st, None, claude_screen("❯ ok")), Err(UnavailableReason::DraftPresent), "{st}");
            assert_eq!(prompt(st, None, dialog.clone()), Err(UnavailableReason::RequestPending), "{st}");
            assert_eq!(prompt(st, None, menu.clone()), Err(UnavailableReason::MenuOpen), "{st}");
        }
        // Herdr's own `blocked` without a dialog read: its prompt refuses.
        assert_eq!(prompt("blocked", None, ScreenState::Unknown { why: "no_input_box" }), Err(UnavailableReason::AtTerminalPrompt));
    }

    /// A message is refused while omp's form counts down, as for any open
    /// form (no Send anyway into it). Before: `at_terminal_prompt`.
    #[test]
    fn a_message_is_refused_while_omps_form_counts_down() {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../yahui-agents/tests/fixtures/screens/omp/ask-timeout-14s.txt");
        let form = yahui_agents::screen::pi::read_omp(&Screen::from_text(&std::fs::read_to_string(p).unwrap()));
        assert_eq!(prompt("blocked", None, form), Err(UnavailableReason::RequestPending));
    }

    #[test]
    fn without_a_status_stop_stays_off_while_the_box_is_shown() {
        let c = Conv {
            agent: agents::find("claude").expect("claude"),
            session_id: "s1".into(),
            path: None,
            parent: None,
            terminal: Some("term-1".into()),
            binding: Some(BindingToken::from("bt_1")),
            reader: None,
            turn_runs: false,
            signed_out: false,
        };
        let rt = RuntimeView { runtime_id: "rt-1".into(), session: "main".into(), epoch: "e1".into(), live: true, capabilities: vec![AGENT_INPUT_CAPABILITY.into()], reverse: Default::default() };
        let obs = ScreenObs { state: claude_screen("❯\u{a0}"), status: Some("unknown".into()), at: Instant::now(), record_rev: 1, follow_ups: 0, request: None, deadline: None, answered: None };
        let caps = AgentService::capabilities_of(&c, Some(&terminal("unknown", None)), Some(&rt), None, Some(&obs), None, false, false, None);
        assert_eq!(caps.unavailable.get(AGENT_INTERRUPT), Some(&UnavailableReason::StatusUnknown));
    }
}

#[cfg(test)]
mod settled_tests {
    use super::*;
    use crate::engine::EngineConfig;
    use crate::fake::FakeBackend;
    use crate::ids::IdDeriver;
    use crate::metered::MeteredBackend;
    use serde_json::json;
    use yahui_protocol::network::{LatencyKind, Meter, Purpose};

    /// Process probes so far: `Backend::terminal_process` calls (no screen
    /// is read here: nothing watches a conversation).
    fn probes(m: &Meter) -> u64 {
        m.snapshot().purposes.iter().find(|p| p.purpose == Purpose::Screen).map_or(0, |p| p.out.messages)
    }

    fn set(fb: &FakeBackend, p: serde_json::Value) {
        let mut p = p;
        p["session"] = json!("main");
        p["terminal_id"] = json!("term-1");
        fb.control("fake.set_terminal", &p).unwrap().unwrap();
    }

    fn binding(svc: &AgentService, engine: &Engine) -> Option<(Option<BindingToken>, &'static str)> {
        let t = engine.live_terminals().into_iter().find(|t| t.agent.is_some())?;
        svc.inner.lock().unwrap().bindings.get(&t.id).map(|b| (b.token.clone(), b.reason))
    }

    /// An agent bound once is not probed again at every tick: only when its
    /// status changes, its process ends, or the recheck interval passed.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_settled_binding_is_not_probed_at_every_tick() {
        let dir = tempfile::tempdir().unwrap();
        let fb = Arc::new(FakeBackend::open(None).unwrap());
        let meter = Arc::new(Meter::new(LatencyKind::Call));
        let backend: Arc<dyn Backend> = Arc::new(MeteredBackend::new(fb.clone(), meter.clone()));
        let engine = Engine::new(
            Arc::new(IdDeriver::new(&[3; 32], MachineId::from("m_t"))),
            backend,
            "c_test".into(),
            EngineConfig { min_refresh_interval: Duration::ZERO, watch_queue_bytes: 1 << 20, home: Some(dir.path().to_string_lossy().into_owned()) },
        );
        // A real process stands in for the agent; its session is the one
        // the backend reports (as Herdr's integration does).
        let mut agent = std::process::Command::new("sleep").arg("60").spawn().unwrap();
        set(&fb, json!({"agent": "claude", "status": "idle", "pid": agent.id(), "reported": {"agent": "claude", "kind": "id", "value": "11111111-2222-3333-4444-555555555555"}}));
        engine.refresh_all().await;
        tokio::spawn(engine.clone().run());
        // Every terminal fits in one tick's budget; the others run no agent
        // and are probed at every tick.
        let cfg = AgentConfig { env: Some(Env::from_home(dir.path())), probes_per_tick: 64, recheck_interval: Duration::from_millis(600), ..AgentConfig::default() };
        let svc = AgentService::new(engine.clone(), cfg);
        let others = engine.live_terminals().len() as u64 - 1;
        // The agent terminal's probes in `n` ticks.
        let ticks = |n: u64| {
            let (svc, meter) = (svc.clone(), meter.clone());
            async move {
                let before = probes(&meter);
                for _ in 0..n {
                    svc.bind_tick().await;
                }
                probes(&meter) - before - n * others
            }
        };

        assert_eq!(ticks(1).await, 1);
        let (token, proof) = binding(&svc, &engine).expect("a binding");
        assert!(token.is_some(), "bound ({proof})");
        assert_eq!(ticks(5).await, 0, "a settled binding is not probed again");

        // A status change is probed once, then it is settled again.
        set(&fb, json!({"status": "working"}));
        for _ in 0..200 {
            if engine.live_terminals().iter().any(|t| t.status.as_ref().is_some_and(|s| s.state == "working")) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(ticks(3).await, 1);

        // The recheck interval.
        tokio::time::sleep(Duration::from_millis(700)).await;
        assert_eq!(ticks(3).await, 1);

        // The process ended: probed, and the binding goes.
        agent.kill().unwrap();
        agent.wait().unwrap();
        assert_eq!(ticks(1).await, 1);
        assert_eq!(binding(&svc, &engine).map(|b| b.0), Some(None), "unbound after its process ended");
    }

    /// A source that has just started does not say a conversation is gone
    /// before it can know: until the binder has probed every live terminal
    /// once, a watch of a conversation it does not know is refused
    /// `index_not_ready`, the agent's own included. After that pass a
    /// conversation that does not exist is `target_stale`, and the agent's
    /// is served.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_unknown_conversation_is_not_ready_until_every_terminal_was_probed_once() {
        let dir = tempfile::tempdir().unwrap();
        let fb = Arc::new(FakeBackend::open(None).unwrap());
        let backend: Arc<dyn Backend> = fb.clone();
        let engine = Engine::new(
            Arc::new(IdDeriver::new(&[3; 32], MachineId::from("m_t"))),
            backend,
            "c_test".into(),
            EngineConfig { min_refresh_interval: Duration::ZERO, watch_queue_bytes: 1 << 20, home: Some(dir.path().to_string_lossy().into_owned()) },
        );
        let mut agent = std::process::Command::new("sleep").arg("60").spawn().unwrap();
        let session = "11111111-2222-3333-4444-555555555555";
        set(&fb, json!({"agent": "claude", "status": "idle", "pid": agent.id(), "reported": {"agent": "claude", "kind": "id", "value": session}}));
        engine.refresh_all().await;
        let cfg = AgentConfig { env: Some(Env::from_home(dir.path())), probes_per_tick: 64, ..AgentConfig::default() };
        let svc = AgentService::new(engine.clone(), cfg);
        let theirs = svc.conversation_id(agents::find("claude").unwrap(), session, None);
        let watch = |conversation: ConversationId| {
            let svc = svc.clone();
            async move {
                let p: AgentWatchParams = serde_json::from_value(json!({"machine_id": "m_t", "conversation_id": conversation})).unwrap();
                svc.watch(p, Arc::new(tokio::sync::Notify::new()), false).await.map(|_| ())
            }
        };

        for c in [ConversationId::from("c_nobody"), theirs.clone()] {
            let e = watch(c).await.unwrap_err();
            assert_eq!((&e.code, &e.retry), (&ApiErrorCode::IndexNotReady, &Retry::Safe), "{e}");
        }
        assert_eq!(
            svc.conversation_cwd(&ConversationId::from("c_nobody")).unwrap_err().code,
            ApiErrorCode::IndexNotReady
        );

        svc.bind_tick().await;
        let e = watch(ConversationId::from("c_nobody")).await.unwrap_err();
        assert_eq!((&e.code, &e.retry), (&ApiErrorCode::TargetStale, &Retry::AfterResync), "{e}");
        assert_eq!(svc.conv_place(&ConversationId::from("c_nobody")).err().map(|e| e.code), Some(ApiErrorCode::TargetStale));
        if let Err(e) = watch(theirs).await {
            panic!("the agent's conversation is served: {e}");
        }
        agent.kill().unwrap();
        agent.wait().unwrap();
    }
}

#[cfg(test)]
mod self_status_tests {
    //! What an agent writes for its own process, through the service with
    //! the fake backend (no process is started: the binding is set as the
    //! binder sets it, the record is hand-written): the status that stands
    //! in for an unknown one, the times the end rules of 03.03 §7.1 go by,
    //! and the correction of the backend's idle or done to working (03.03
    //! §7, `activity`). Every record here is CONSTRUCTED with invented text,
    //! ids and times.
    use super::sub_agent_tests::{agent_note, answer, append, call, files, launch, launch_at, notified, prompt, shell};
    use super::*;
    use crate::engine::EngineConfig;
    use crate::fake::FakeBackend;
    use crate::ids::IdDeriver;
    use serde_json::json;
    use yahui_agents::binding::SessionRef;

    const PID: u32 = 4242;
    const START: &str = "Mon Dec 7 09:35:50 2026";

    /// When the process of the record started (Unix ms), as it says
    /// (2026-12-07T09:35:50Z).
    const STARTED_AT: i64 = 1_796_636_150_000;

    /// When the record's status last changed (Unix ms), as it says.
    const STATUS_AT: i64 = 1_796_636_160_000;

    fn at(s: &str) -> i64 {
        agents::unix_ms_from_rfc3339(s).unwrap()
    }

    /// Writes the Claude Code record of process `pid` (`start`: its start
    /// as the process table says it) under `home`: `status`, changed at
    /// `at` (Unix ms); `started`: its `startedAt`.
    fn record_of(home: &std::path::Path, pid: u32, start: &str, status: &str, at: i64, started: Option<i64>) {
        let sessions = home.join(".claude/sessions");
        std::fs::create_dir_all(&sessions).unwrap();
        let mut rec = json!({"pid": pid, "sessionId": "0199a0a0-0000-7000-8000-00000000abcd", "cwd": "/w", "procStart": start, "kind": "interactive", "status": status, "statusUpdatedAt": at});
        if let Some(s) = started {
            rec["startedAt"] = s.into();
        }
        std::fs::write(sessions.join(format!("{pid}.json")), rec.to_string()).unwrap();
    }

    /// Writes the bound process's record under `home`: `status`, changed
    /// at `at` (Unix ms).
    fn record(home: &std::path::Path, status: &str, at: i64) {
        record_of(home, PID, START, status, at, Some(STARTED_AT));
    }

    /// A service over the fake backend with the user's files under `home`,
    /// its terminal named Claude Code by the backend with `status`; a
    /// reader nobody watches closes at the next poll.
    async fn service(home: &std::path::Path, status: &str) -> (Arc<Engine>, Arc<AgentService>, TerminalId, Env) {
        service_with(home, status, AgentConfig::default().max_readers).await
    }

    /// [`service`] with at most `max_readers` readers.
    async fn service_with(home: &std::path::Path, status: &str, max_readers: usize) -> (Arc<Engine>, Arc<AgentService>, TerminalId, Env) {
        let fb = Arc::new(FakeBackend::open(None).unwrap());
        let backend: Arc<dyn Backend> = fb.clone();
        let engine = Engine::new(
            Arc::new(IdDeriver::new(&[3; 32], MachineId::from("m_t"))),
            backend,
            "c_test".into(),
            EngineConfig { min_refresh_interval: Duration::ZERO, watch_queue_bytes: 1 << 20, home: Some(home.to_string_lossy().into_owned()) },
        );
        // Herdr's catalog for a Claude Code it names through its session
        // hook while it does not recognise the process: status `unknown`.
        fb.control("fake.set_terminal", &json!({"session": "main", "terminal_id": "term-1", "agent": "claude", "status": status})).unwrap().unwrap();
        engine.refresh_all().await;
        let env = Env::from_home(home);
        let svc = AgentService::new(engine.clone(), AgentConfig { env: Some(env.clone()), idle_reader: Duration::ZERO, max_readers, ..AgentConfig::default() });
        let id = engine.live_terminals().into_iter().find(|t| t.agent.is_some()).expect("the agent terminal").id;
        (engine, svc, id, env)
    }

    /// [`service`] with its terminal bound (as the binder binds it) to the
    /// process of [`record`]; with `path`, also to conversation `c_1` read
    /// from that file.
    async fn bound(home: &std::path::Path, status: &str, detected: bool, path: Option<PathBuf>) -> (Arc<Engine>, Arc<AgentService>, TerminalId, Env) {
        bound_with(home, status, detected, path, AgentConfig::default().max_readers).await
    }

    /// [`bound`] with at most `max_readers` readers.
    async fn bound_with(home: &std::path::Path, status: &str, detected: bool, path: Option<PathBuf>, max_readers: usize) -> (Arc<Engine>, Arc<AgentService>, TerminalId, Env) {
        let (engine, svc, id, env) = service_with(home, status, max_readers).await;
        let def = agents::find("claude").unwrap();
        let mut inner = svc.inner.lock().unwrap();
        inner.bindings.insert(
            id.clone(),
            Bind {
                agent: def,
                process: Some(ProcessKey { pid: PID, start: START.into() }),
                conversation: Some(ConversationId::from("c_1")),
                token: Some(BindingToken::from("b_1")),
                reason: "process_record",
                revision: 1,
                observed_at: String::new(),
                moved: None,
                detected,
                status: None,
                times: ProcessTimes::default(),
                shell_seen: None,
                screen_holds: false,
            },
        );
        if path.is_some() {
            let c = Conv { agent: def, session_id: "s1".into(), path, parent: None, terminal: Some(id.clone()), binding: Some(BindingToken::from("b_1")), reader: None, turn_runs: false, signed_out: false };
            inner.convs.insert(ConversationId::from("c_1"), c);
        }
        drop(inner);
        (engine, svc, id, env)
    }

    /// The times the binding of `id` keeps.
    fn times(svc: &AgentService, id: &TerminalId) -> ProcessTimes {
        svc.inner.lock().unwrap().bindings.get(id).map(|b| b.times).unwrap_or_default()
    }

    /// The terminal's published status.
    fn published(engine: &Engine, id: &TerminalId) -> TerminalStatus {
        engine.terminal(id.as_str()).and_then(|t| t.status).expect("a status")
    }

    /// A new watch of `conversation`.
    async fn watch(svc: &Arc<AgentService>, conversation: &str) -> (AgentWatchResult, Arc<WatchQueue>) {
        let p: AgentWatchParams = serde_json::from_value(json!({"machine_id": "m_t", "conversation_id": conversation})).unwrap();
        svc.watch(p, Arc::new(tokio::sync::Notify::new()), false).await.unwrap()
    }

    /// Reads the record and the conversation again, as the binder and the
    /// poller do, and brings `live` up to the watch's last patch.
    async fn tick(svc: &Arc<AgentService>, env: &Env, q: &WatchQueue, live: &mut LiveState) {
        svc.refresh_self_status(Some(env.clone())).await;
        svc.poll_tick().await;
        q.activate();
        while let (Some(e), _) = q.pop() {
            let v: serde_json::Value = serde_json::from_str(e.data.get()).unwrap();
            if let Some(l) = v.get("live").filter(|l| !l.is_null()) {
                *live = serde_json::from_value(l.clone()).unwrap();
            }
        }
    }

    /// A terminal the backend names Claude Code for with `status`, bound to
    /// a process whose Claude Code record says `idle`; the published
    /// terminal after one status refresh, and `prompt.submit` for it.
    async fn refreshed(status: &str, detected: bool) -> (Terminal, Result<(), UnavailableReason>) {
        let dir = tempfile::tempdir().unwrap();
        record(dir.path(), "idle", STATUS_AT);
        let (engine, svc, id, env) = bound(dir.path(), status, detected, None).await;
        svc.refresh_self_status(Some(env)).await;
        engine.republish();
        let t = engine.terminal(id.as_str()).unwrap();
        let def = agents::find("claude").unwrap();
        let c = Conv { agent: def, session_id: "s1".into(), path: None, parent: None, terminal: Some(id), binding: Some(BindingToken::from("b_1")), reader: None, turn_runs: false, signed_out: false };
        let rt = RuntimeView { runtime_id: "rt-1".into(), session: "main".into(), epoch: "e1".into(), live: true, capabilities: vec![AGENT_INPUT_CAPABILITY.into()], reverse: Default::default() };
        let caps = AgentService::capabilities_of(&c, Some(&t), Some(&rt), None, None, None, false, false, None);
        let prompt = match caps.unavailable.get(PROMPT_SUBMIT) {
            Some(r) => Err(*r),
            None => Ok(()),
        };
        (t, prompt)
    }

    /// The terminal's published `conversation_title` after a republish.
    fn published_title(engine: &Engine, id: &TerminalId) -> Option<String> {
        engine.republish();
        engine.terminal(id.as_str()).and_then(|t| t.conversation_title)
    }

    fn add_line(path: &std::path::Path, line: serde_json::Value) {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(path).unwrap();
        writeln!(f, "{line}").unwrap();
    }

    /// An agent terminal's title in the catalog leaves out the agent's own
    /// state marks: omp's `π` and the mark after it (a spinner frame while
    /// it works, `>` at rest), whether or not the terminal is bound; a title
    /// not in the agent's form, and another agent's, stay as the backend
    /// gives them. Before: the catalog carried the backend's title, which
    /// changed with every frame.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_agent_terminals_title_leaves_out_the_agents_state_marks() {
        let dir = tempfile::tempdir().unwrap();
        let fb = Arc::new(FakeBackend::open(None).unwrap());
        let backend: Arc<dyn Backend> = fb.clone();
        let engine = Engine::new(
            Arc::new(IdDeriver::new(&[3; 32], MachineId::from("m_t"))),
            backend,
            "c_test".into(),
            EngineConfig { min_refresh_interval: Duration::ZERO, watch_queue_bytes: 1 << 20, home: Some(dir.path().to_string_lossy().into_owned()) },
        );
        engine.refresh_all().await;
        let _svc = AgentService::new(engine.clone(), AgentConfig { env: Some(Env::from_home(dir.path())), ..AgentConfig::default() });
        let mut got = Vec::new();
        for (agent, title) in [("omp", "π ⠙ work-a"), ("omp", "π ⡆ work-a"), ("omp", "π > Write the notes"), ("omp", "zsh"), ("codex", "π ⠙ work-a")] {
            fb.control("fake.set_terminal", &json!({"session": "main", "terminal_id": "term-1", "agent": agent, "title": title})).unwrap().unwrap();
            engine.reread("main").await;
            engine.republish();
            let id = engine.live_terminals().into_iter().find(|t| t.agent.is_some()).expect("the agent terminal").id;
            got.push(engine.terminal(id.as_str()).and_then(|t| t.title));
        }
        let got: Vec<Option<&str>> = got.iter().map(Option::as_deref).collect();
        assert_eq!(got, vec![Some("work-a"), Some("work-a"), Some("Write the notes"), Some("zsh"), Some("π ⠙ work-a")]);
    }

    /// The catalog carries the bound conversation's title for a terminal
    /// nobody watches: read at the binder's tick with the agent's bounded
    /// read (no reader is started, so nothing reads its items), again only
    /// when the file changed; another session in the pane publishes its
    /// own; no bound conversation, none. Before: the catalog had no title.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_catalog_carries_the_bound_conversations_title_without_a_reader() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s1.jsonl");
        add_line(&path, json!({"type": "ai-title", "aiTitle": "Fix the parser"}));
        let (engine, svc, id, _env) = bound(dir.path(), "idle", false, Some(path.clone())).await;
        assert_eq!(published_title(&engine, &id), None, "not read yet");
        assert!(svc.refresh_titles().await);
        assert_eq!(published_title(&engine, &id).as_deref(), Some("Fix the parser"));
        let c1 = ConversationId::from("c_1");
        assert!(svc.inner.lock().unwrap().convs[&c1].reader.is_none(), "no reader: no item is read");
        // The file did not change: nothing is read, nothing changes.
        assert!(!svc.refresh_titles().await);
        // Renamed by the user.
        add_line(&path, json!({"type": "custom-title", "customTitle": "Release notes"}));
        assert!(svc.refresh_titles().await);
        assert_eq!(published_title(&engine, &id).as_deref(), Some("Release notes"));
        // A new session in the pane: its own title, none until it has one.
        let path2 = dir.path().join("s2.jsonl");
        add_line(&path2, json!({"type": "user", "message": {"content": "hello"}}));
        {
            let mut inner = svc.inner.lock().unwrap();
            let def = inner.convs[&c1].agent;
            inner.convs.get_mut(&c1).unwrap().terminal = None;
            let c2 = Conv { agent: def, session_id: "s2".into(), path: Some(path2.clone()), parent: None, terminal: Some(id.clone()), binding: Some(BindingToken::from("b_2")), reader: None, turn_runs: false, signed_out: false };
            inner.convs.insert(ConversationId::from("c_2"), c2);
            let b = inner.bindings.get_mut(&id).unwrap();
            (b.conversation, b.token, b.revision) = (Some(ConversationId::from("c_2")), Some(BindingToken::from("b_2")), 2);
        }
        svc.refresh_titles().await;
        assert_eq!(published_title(&engine, &id), None);
        add_line(&path2, json!({"type": "ai-title", "aiTitle": "Second session"}));
        assert!(svc.refresh_titles().await);
        assert_eq!(published_title(&engine, &id).as_deref(), Some("Second session"));
        // No bound conversation: none.
        {
            let mut inner = svc.inner.lock().unwrap();
            let b = inner.bindings.get_mut(&id).unwrap();
            (b.conversation, b.token) = (None, None);
        }
        assert_eq!(published_title(&engine, &id), None);
    }

    /// While a conversation is read its reader's `info.title` is the
    /// catalog's (a title the bounded read does not reach included), and it
    /// stands after the reader closes when the file's end holds no title.
    /// Before: the catalog had no title.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_read_conversations_title_is_its_readers_and_stays_after() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s1.jsonl");
        add_line(&path, json!({"type": "ai-title", "aiTitle": "Early title"}));
        for _ in 0..80 {
            add_line(&path, json!({"type": "progress", "text": "x".repeat(1000)}));
        }
        let (engine, svc, id, _env) = bound(dir.path(), "idle", false, Some(path.clone())).await;
        svc.refresh_titles().await;
        assert_eq!(published_title(&engine, &id), None, "beyond the bounded read");
        let (_res, _q) = watch(&svc, "c_1").await;
        svc.poll_tick().await;
        assert_eq!(published_title(&engine, &id).as_deref(), Some("Early title"));
        drop(_q);
        // The reader closes (nobody watches); the file changes without a title.
        svc.poll_tick().await;
        svc.poll_tick().await;
        add_line(&path, json!({"type": "progress", "text": "more"}));
        svc.refresh_titles().await;
        assert_eq!(published_title(&engine, &id).as_deref(), Some("Early title"));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_agents_own_status_stands_in_for_an_unknown_one_whoever_named_it() {
        // Named by the backend (its session hook), not detected by Yahui.
        let (t, prompt) = refreshed("unknown", false).await;
        let s = t.status.unwrap();
        assert_eq!((s.state.as_str(), s.source), ("idle", StatusSource::ProgramReported));
        assert_eq!(prompt, Ok(()));
        // Detected by Yahui: the same.
        let (t, prompt) = refreshed("unknown", true).await;
        assert_eq!(t.status.unwrap().state, "idle");
        assert_eq!(prompt, Ok(()));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_status_the_backend_reports_stands() {
        let (t, prompt) = refreshed("blocked", false).await;
        assert_eq!(t.status.unwrap().state, "blocked");
        assert_eq!(prompt, Err(UnavailableReason::AtTerminalPrompt));
    }

    /// The moment since which no shell runs, over a run of reads: taken at
    /// the second read in a row that shows it, kept through words that a
    /// turn or a shell runs and through a failed read (which breaks a run),
    /// moved only to a later moment; the start kept once read, also when a
    /// read has none. Before: each read replaced both.
    #[test]
    fn the_moment_no_shell_runs_is_taken_after_two_reads_and_kept() {
        let rec = |status: &'static str, since: Option<i64>, started: Option<i64>| Some(agents::ProcessRecord { status: Some(Ok(status)), started_at: started, no_shell_since: since });
        let (t0, t1, t2) = (STATUS_AT - 60_000, STATUS_AT, STATUS_AT + 60_000);
        let steps = [
            (rec("idle", Some(t1), Some(STARTED_AT)), None, "seen once"),
            (rec("idle", Some(t1), Some(STARTED_AT)), Some(t1), "twice in a row"),
            (rec("working", None, Some(STARTED_AT)), Some(t1), "a turn runs"),
            (rec("idle", None, None), Some(t1), "a shell runs, no start written"),
            (None, Some(t1), "a failed read"),
            (rec("idle", Some(t2), None), Some(t1), "a later moment seen once"),
            (None, Some(t1), "a failed read between"),
            (rec("idle", Some(t2), None), Some(t1), "seen once again"),
            (rec("idle", Some(t2), None), Some(t2), "twice in a row"),
            (rec("idle", Some(t0), None), Some(t2), "an earlier moment seen once"),
            (rec("idle", Some(t0), None), Some(t2), "an earlier moment twice"),
        ];
        let mut kept = ProcessTimes::default();
        let mut seen = None;
        for (i, (r, want, what)) in steps.into_iter().enumerate() {
            kept.take(r.as_ref(), &mut seen);
            assert_eq!((kept.started_at, kept.no_shell_since), (Some(STARTED_AT), want), "read {i}: {what}");
        }
    }

    /// Through the binder's reads: the start from the first read, the
    /// moment since which no shell runs from the second, and both kept
    /// through a failed read (the pid now another process's). Before: the
    /// moment was taken at the first read, and a failed read dropped both.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_times_are_kept_from_the_agents_own_record_through_a_failed_read() {
        for (status, detected) in [("unknown", false), ("blocked", false), ("idle", true)] {
            let dir = tempfile::tempdir().unwrap();
            record(dir.path(), "idle", STATUS_AT);
            let (_engine, svc, id, env) = bound(dir.path(), status, detected, None).await;
            svc.refresh_self_status(Some(env.clone())).await;
            assert_eq!(times(&svc, &id), ProcessTimes { started_at: Some(STARTED_AT), no_shell_since: None }, "{status}");
            svc.refresh_self_status(Some(env.clone())).await;
            let kept = ProcessTimes { started_at: Some(STARTED_AT), no_shell_since: Some(STATUS_AT) };
            assert_eq!(times(&svc, &id), kept, "{status}");
            record_of(dir.path(), PID, "Tue Dec 8 10:00:00 2026", "busy", STATUS_AT + 1, Some(STARTED_AT + 86_400_000));
            svc.refresh_self_status(Some(env)).await;
            assert_eq!(times(&svc, &id), kept, "{status}");
        }
    }

    /// A process record with no `status` yet (Claude Code's first 60–110 ms,
    /// observed 2.1.337) publishes no status of the agent's own (the
    /// backend's `unknown` stands, not `idle`) and says nothing about shells:
    /// two such reads take no moment, and one between two reads of the same
    /// `idle` breaks their run, so the moment is taken only at the next
    /// second read in a row.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_process_record_without_a_status_says_nothing_yet() {
        let dir = tempfile::tempdir().unwrap();
        let starting = |home: &std::path::Path| {
            let rec = json!({"pid": PID, "sessionId": "0199a0a0-0000-7000-8000-00000000abcd", "cwd": "/w", "procStart": START, "kind": "interactive", "startedAt": STARTED_AT});
            std::fs::write(home.join(".claude/sessions").join(format!("{PID}.json")), rec.to_string()).unwrap();
        };
        record(dir.path(), "idle", STATUS_AT);
        starting(dir.path());
        let (engine, svc, id, env) = bound(dir.path(), "unknown", false, None).await;
        for _ in 0..2 {
            svc.refresh_self_status(Some(env.clone())).await;
        }
        engine.republish();
        assert_eq!(published(&engine, &id).state, "unknown");
        assert_eq!(times(&svc, &id), ProcessTimes { started_at: Some(STARTED_AT), no_shell_since: None });

        let reads = [(true, None), (false, None), (true, None), (true, Some(STATUS_AT))];
        for (i, (idle, want)) in reads.into_iter().enumerate() {
            if idle {
                record(dir.path(), "idle", STATUS_AT);
            } else {
                starting(dir.path());
            }
            svc.refresh_self_status(Some(env.clone())).await;
            assert_eq!(times(&svc, &id).no_shell_since, want, "read {i}");
        }
    }

    /// A binding to another process starts with no moment kept and with
    /// its start, read as the binding is made; the same process bound again
    /// (its session found) keeps what was kept. Before: a new binding had
    /// no start until the binder's next read, and the same process bound
    /// again lost what was kept.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_binding_to_another_process_starts_with_none_but_its_start() {
        let dir = tempfile::tempdir().unwrap();
        record(dir.path(), "idle", STATUS_AT);
        let (_engine, svc, id, env) = bound(dir.path(), "idle", false, None).await;
        svc.refresh_self_status(Some(env.clone())).await;
        svc.refresh_self_status(Some(env.clone())).await;
        assert_eq!(times(&svc, &id).no_shell_since, Some(STATUS_AT));
        // The agent started again in the terminal: another process.
        let other = ProcessKey { pid: 4343, start: "Tue Dec 8 10:00:00 2026".into() };
        let later = STARTED_AT + 86_400_000;
        record_of(dir.path(), other.pid, &other.start, "idle", later + 10_000, Some(later));
        let def = agents::find("claude").unwrap();
        assert!(svc.apply(&id, def, Resolution::NotStarted { process: other.clone() }));
        assert_eq!(times(&svc, &id), ProcessTimes { started_at: Some(later), no_shell_since: None });
        svc.refresh_self_status(Some(env.clone())).await;
        svc.refresh_self_status(Some(env)).await;
        let kept = ProcessTimes { started_at: Some(later), no_shell_since: Some(later + 10_000) };
        assert_eq!(times(&svc, &id), kept);
        let session = SessionRef { agent: "claude", session_id: "s2".into(), path: None };
        assert!(svc.apply(&id, def, Resolution::Bound { process: other, session, proof: "process_record", others: Vec::new() }));
        assert_eq!(times(&svc, &id), kept);
    }

    /// A binding the binder makes knows its process's start before the
    /// first read of its conversation: work begun before the process
    /// started is `interrupted` in the first snapshot, and no file of a
    /// sub-agent the process before left unfinished is opened. Before: the
    /// start came with the binder's next read, and the first read listed
    /// that sub-agent running and read its file.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_new_binding_knows_its_process_start_before_its_first_read() {
        let (dir, path, child) = files();
        // A sub-agent launched in January, long before the process started.
        append(&path, &launch());
        append(&child, &[answer("c1", "2026-01-01T00:00:02.000Z", true, "Checking.")]);
        record(dir.path(), "busy", STATUS_AT);
        let (_engine, svc, id, _env) = service(dir.path(), "idle").await;
        let def = agents::find("claude").unwrap();
        let session = SessionRef { agent: "claude", session_id: "s1".into(), path: Some(path) };
        assert!(svc.apply(&id, def, Resolution::Bound { process: ProcessKey { pid: PID, start: START.into() }, session, proof: "process_record", others: Vec::new() }));
        assert_eq!(times(&svc, &id).started_at, Some(STARTED_AT));
        let conv = svc.inner.lock().unwrap().bindings.get(&id).and_then(|b| b.conversation.clone()).expect("bound");
        let (w, _q) = watch(&svc, conv.as_str()).await;
        let live = w.snapshot.live.expect("live");
        let agent = live.tasks.iter().find(|t| t.kind == TaskKind::BackgroundAgent).expect("the agent's task");
        assert_eq!((agent.state.clone(), agent.ended_at.as_deref()), (TaskState::Interrupted, None));
        let reader = svc.inner.lock().unwrap().convs.get(&conv).and_then(|c| c.reader.clone()).expect("its reader");
        assert!(reader.lock().unwrap().child_work.open.is_empty(), "no sub-agent file is opened");
    }

    /// A shell the process said had ended (its `idle` read twice in a row)
    /// stays ended when the process then says a turn or a shell runs: the
    /// main session's is `interrupted` with no end time, the sub-agent's is
    /// not listed; a moment read once ends nothing. For a terminal the
    /// backend names the agent for as for one Yahui detected. Before: the
    /// moment was the current word's, taken at the first read, and the
    /// shells ran again at the next `busy` or `shell`.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_shell_the_process_said_ended_stays_ended_through_later_words() {
        for detected in [false, true] {
            let (dir, path, child) = files();
            append(&path, &launch_at(["2026-12-07T09:36:00.000Z", "2026-12-07T09:36:00.500Z", "2026-12-07T09:36:00.600Z"]));
            append(&path, &shell("p", "2026-12-07T09:36:01.000Z", false, "toolu_main", "bsh-main"));
            append(&path, &[answer("a2", "2026-12-07T09:36:02.000Z", false, "Both run.")]);
            append(&child, &shell("c", "2026-12-07T09:36:01.500Z", true, "toolu_shell", "bsh-1"));
            append(&child, &[answer("c3", "2026-12-07T09:36:02.000Z", true, "Waiting on the check.")]);
            record(dir.path(), "shell", at("2026-12-07T09:36:03.000Z"));
            let (_engine, svc, _id, env) = bound(dir.path(), "idle", detected, Some(path)).await;
            svc.refresh_self_status(Some(env.clone())).await;
            let (w, q) = watch(&svc, "c_1").await;
            let mut live = w.snapshot.live.expect("live");
            let shells = |l: &LiveState| l.tasks.iter().filter(|t| t.kind == TaskKind::BackgroundShell).map(|t| (t.id.as_str().to_owned(), t.state.clone(), t.ended_at.clone(), t.duration_ms)).collect::<Vec<_>>();
            let run = vec![("bsh-main".to_owned(), TaskState::Running, None, None), ("bsh-1".to_owned(), TaskState::Running, None, None)];
            let ended = vec![("bsh-main".to_owned(), TaskState::Interrupted, None, None)];
            assert_eq!(shells(&live), run, "detected: {detected}");
            let reads = [("idle", "09:40:00", &run), ("idle", "09:40:00", &ended), ("busy", "09:41:00", &ended), ("shell", "09:42:00", &ended), ("idle", "09:43:00", &ended)];
            for (n, (status, time, want)) in reads.into_iter().enumerate() {
                record(dir.path(), status, at(&format!("2026-12-07T{time}.000Z")));
                tick(&svc, &env, &q, &mut live).await;
                assert_eq!(&shells(&live), want, "read {n} ({status}), detected: {detected}");
            }
        }
    }

    /// One poll of `conversation` on this thread (so the adapter's clock is
    /// this thread's, [`yahui_agents::codex::clock`]): the live states its
    /// patches carry.
    fn poll_here(svc: &AgentService, conversation: &str) -> Vec<LiveState> {
        let id = ConversationId::from(conversation);
        let reader = svc.inner.lock().unwrap().convs.get(&id).and_then(|c| c.reader.clone()).expect("its reader");
        let mut r = reader.lock().unwrap();
        svc.advance(&id, &mut r)
            .into_iter()
            .filter_map(|o| serde_json::from_str::<serde_json::Value>(o.full.data.get()).ok()?.get("live").filter(|l| !l.is_null()).cloned())
            .map(|l| serde_json::from_value(l).unwrap())
            .collect()
    }

    /// What changes with time alone comes in through the adapter on every
    /// poll, though no input of the build changed: a usage limit is over at
    /// its reset with no new record, built once and published.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_limit_is_over_at_its_reset_with_no_new_record() {
        let (dir, path, _child) = files();
        let now = yahui_agents::codex::clock::unix_ms() / 1000;
        let t = |s: i64| agents::rfc3339_from_unix(now - 60 + s);
        append(&path, &super::sub_agent_tests::limited(&t, now + 3600, None));
        record(dir.path(), "idle", STATUS_AT);
        let (_engine, svc, _id, _env) = bound(dir.path(), "idle", false, Some(path)).await;
        let (w, _q) = watch(&svc, "c_1").await;
        assert!(w.snapshot.live.and_then(|l| l.limit).is_some(), "a usage limit");
        assert!(poll_here(&svc, "c_1").is_empty(), "nothing learned");
        let before = builds(&svc, "c_1");
        yahui_agents::codex::clock::advance(Duration::from_secs(2 * 3600));
        let lives = poll_here(&svc, "c_1");
        assert_eq!(lives.len(), 1, "{lives:?}");
        assert_eq!(lives[0].limit, None);
        assert_eq!(builds(&svc, "c_1"), before + 1);
    }

    /// An activity whose terminal has no status has the time it was first
    /// seen so, not the time of whichever build ran last: a build for a new
    /// record keeps it. Before: every build stamped its own time.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_activity_without_a_status_keeps_the_time_it_was_first_seen() {
        let (dir, path, _child) = files();
        append(&path, &[prompt("u1", "2026-12-07T09:36:00.000Z", "go"), answer("a1", "2026-12-07T09:36:01.000Z", false, "Done.")]);
        let fb = Arc::new(FakeBackend::open(None).unwrap());
        let backend: Arc<dyn Backend> = fb.clone();
        let engine = Engine::new(
            Arc::new(IdDeriver::new(&[3; 32], MachineId::from("m_t"))),
            backend,
            "c_test".into(),
            EngineConfig { min_refresh_interval: Duration::ZERO, watch_queue_bytes: 1 << 20, home: Some(dir.path().to_string_lossy().into_owned()) },
        );
        fb.control("fake.set_terminal", &json!({"session": "main", "terminal_id": "term-1", "agent": "claude", "status": null})).unwrap().unwrap();
        engine.refresh_all().await;
        let svc = AgentService::new(engine.clone(), AgentConfig { env: Some(Env::from_home(dir.path())), idle_reader: Duration::ZERO, ..AgentConfig::default() });
        let id = engine.live_terminals().into_iter().find(|t| t.agent.is_some()).expect("the agent terminal").id;
        assert!(engine.terminal(id.as_str()).is_some_and(|t| t.status.is_none()), "no status");
        let def = agents::find("claude").unwrap();
        let session = SessionRef { agent: "claude", session_id: "s1".into(), path: Some(path.clone()) };
        assert!(svc.apply(&id, def, Resolution::Bound { process: ProcessKey { pid: PID, start: START.into() }, session, proof: "process_record", others: Vec::new() }));
        let conv = svc.inner.lock().unwrap().bindings.get(&id).and_then(|b| b.conversation.clone()).expect("bound");
        let (w, _q) = watch(&svc, conv.as_str()).await;
        let first = w.snapshot.live.expect("live").activity;
        assert_eq!(first.state, ActivityState::Indeterminate);
        std::thread::sleep(Duration::from_millis(20));
        append(&path, &[prompt("u2", "2026-12-07T09:37:00.000Z", "and again")]);
        let lives = poll_here(&svc, conv.as_str());
        assert_eq!(lives.len(), 1, "the record is published: {lives:?}");
        assert_eq!(lives[0].activity.observed_at, first.observed_at);
    }

    /// How many times the reader of `conversation` built its live state.
    fn builds(svc: &AgentService, conversation: &str) -> u64 {
        let reader = svc.inner.lock().unwrap().convs.get(&ConversationId::from(conversation)).and_then(|c| c.reader.clone()).expect("its reader");
        let n = reader.lock().unwrap().live_builds;
        n
    }

    /// One binder read of the process's record (the terminal republished
    /// when it changes, as the binder does) and one poll; the live states
    /// the watch's patches carried, and how many patches came.
    async fn polled(svc: &Arc<AgentService>, engine: &Engine, env: &Env, q: &WatchQueue) -> (usize, Vec<LiveState>) {
        if svc.refresh_self_status(Some(env.clone())).await {
            engine.republish();
        }
        svc.poll_tick().await;
        q.activate();
        let (mut patches, mut lives) = (0, Vec::new());
        while let (Some(e), _) = q.pop() {
            patches += 1;
            let v: serde_json::Value = serde_json::from_str(e.data.get()).unwrap();
            if let Some(l) = v.get("live").filter(|l| !l.is_null()) {
                lives.push(serde_json::from_value(l.clone()).unwrap());
            }
        }
        (patches, lives)
    }

    /// A poll that read no record and found every other input the same
    /// builds no live state and publishes nothing; each kind of input still
    /// builds it once and publishes it: a record of the parent, a record of
    /// a sub-agent, the process's own status, the times it wrote, the
    /// binding. A read of the process's record that changes nothing is no
    /// input. Before: every poll built the live state again.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_poll_that_learned_nothing_builds_and_publishes_nothing() {
        let (dir, path, child) = files();
        append(&path, &launch_at(["2026-12-07T09:36:00.000Z", "2026-12-07T09:36:00.500Z", "2026-12-07T09:36:00.600Z"]));
        append(&path, &shell("p", "2026-12-07T09:36:01.000Z", false, "toolu_main", "bsh-main"));
        append(&path, &[answer("a2", "2026-12-07T09:36:02.000Z", false, "Both run.")]);
        append(&child, &[answer("c1", "2026-12-07T09:36:01.500Z", true, "Checking.")]);
        record(dir.path(), "busy", STATUS_AT);
        let (engine, svc, id, env) = bound(dir.path(), "unknown", false, Some(path.clone())).await;
        svc.refresh_self_status(Some(env.clone())).await;
        engine.republish();
        let (_w, q) = watch(&svc, "c_1").await;
        for _ in 0..2 {
            polled(&svc, &engine, &env, &q).await;
        }
        let task = |l: &LiveState, id: &str| l.tasks.iter().find(|t| t.id.as_str() == id).map(|t| t.state.clone());
        // (what changes, the change, what the live state then says)
        type Step<'a> = (&'a str, Box<dyn Fn(&AgentService) + 'a>, Box<dyn Fn(&LiveState) -> bool + 'a>);
        let steps: Vec<Step> = vec![
            (
                "a record of the parent",
                Box::new(|_: &AgentService| append(&path, &[notified("n1", "2026-12-07T09:37:00.000Z", false, &agent_note(true, "First interim result.")), answer("a3", "2026-12-07T09:37:00.500Z", false, "It waits.")])),
                Box::new(move |l: &LiveState| task(l, "toolu_agent") == Some(TaskState::WaitingBackground)),
            ),
            (
                "a record of the sub-agent",
                Box::new(|_: &AgentService| append(&child, &[answer("c2", "2026-12-07T09:38:00.000Z", true, "Going on.")])),
                Box::new(move |l: &LiveState| task(l, "toolu_agent") == Some(TaskState::Running)),
            ),
            (
                "the process's own status",
                Box::new(|_: &AgentService| record(dir.path(), "shell", at("2026-12-07T09:39:00.000Z"))),
                Box::new(|l: &LiveState| l.activity.state == ActivityState::Idle),
            ),
            (
                "the times the process wrote",
                Box::new(|_: &AgentService| record(dir.path(), "idle", at("2026-12-07T09:40:00.000Z"))),
                Box::new(move |l: &LiveState| task(l, "bsh-main") == Some(TaskState::Interrupted)),
            ),
            (
                "the binding",
                Box::new(|s: &AgentService| s.inner.lock().unwrap().bindings.get_mut(&id).unwrap().conversation = Some(ConversationId::from("c_other"))),
                Box::new(move |l: &LiveState| task(l, "bsh-main") == Some(TaskState::Running)),
            ),
        ];
        for (what, change, gives) in steps {
            let before = builds(&svc, "c_1");
            assert_eq!(polled(&svc, &engine, &env, &q).await.0, 0, "before {what}: nothing is published");
            assert_eq!(builds(&svc, "c_1"), before, "before {what}: nothing is built");
            change(&svc);
            let (mut patches, mut lives) = polled(&svc, &engine, &env, &q).await;
            if what == "the times the process wrote" {
                // The moment is taken at its second read: the first changes nothing.
                assert_eq!((patches, builds(&svc, "c_1")), (0, before), "{what}: its first read");
                (patches, lives) = polled(&svc, &engine, &env, &q).await;
            }
            assert!(patches > 0, "{what}: published");
            assert_eq!(builds(&svc, "c_1"), before + 1, "{what}: built once");
            assert!(lives.last().is_some_and(&gives), "{what}: {lives:?}");
        }
    }

    /// The backend's idle or done is corrected to working, with Stop
    /// offered, only while the agent's own status says it works (`busy`)
    /// and its record shows the main session's turn running, begun in the
    /// bound process (its start known). Each missing fact leaves the
    /// backend's word and offers no Stop: no process record; the agent
    /// saying idle over a turn its record left open; a shell running; a
    /// dialog (`waiting`); the process moved to another session; the turn
    /// begun before the process started; the start not known. Before: the
    /// record's running turn alone made it working.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_backends_word_is_corrected_only_when_the_agent_and_its_record_agree() {
        let now = "2026-12-07T09:36:00.000Z";
        let before = "2026-12-07T09:30:00.000Z";
        // (case, backend, own status, turn begun, start written, moved, working)
        let cases = [
            ("busy over idle", "idle", Some("busy"), now, true, false, true),
            ("busy over done", "done", Some("busy"), now, true, false, true),
            ("no process record", "idle", None, now, true, false, false),
            ("idle over a turn left open", "idle", Some("idle"), now, true, false, false),
            ("a shell runs", "idle", Some("shell"), now, true, false, false),
            ("a dialog", "done", Some("waiting"), now, true, false, false),
            ("moved to another session", "idle", Some("busy"), now, true, true, false),
            ("a turn of the process before", "idle", Some("busy"), before, true, false, false),
            ("the start not known", "idle", Some("busy"), now, false, false, false),
        ];
        for (name, backend, own, turn_at, start, moved, working) in cases {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("s1.jsonl");
            append(&path, &[prompt("u1", turn_at, "build it"), call("a1", turn_at, "toolu_make", "make")]);
            if let Some(own) = own {
                record_of(dir.path(), PID, START, own, STATUS_AT, start.then_some(STARTED_AT));
            }
            let (engine, svc, id, env) = bound(dir.path(), backend, false, Some(path)).await;
            if moved {
                svc.inner.lock().unwrap().bindings.get_mut(&id).unwrap().moved = Some(Moved::To("s2".into()));
            }
            svc.refresh_self_status(Some(env)).await;
            let (w, _q) = watch(&svc, "c_1").await;
            let s = published(&engine, &id);
            let live = w.snapshot.live.expect("live");
            let caps = &w.snapshot.capabilities;
            if working {
                assert_eq!((s.state.as_str(), s.reason.as_deref(), s.source.clone()), ("working", None, StatusSource::Derived), "{name}");
                assert_eq!(live.activity.state, ActivityState::Working, "{name}");
                assert!(caps.allows(AGENT_INTERRUPT), "{name}: {caps:?}");
                assert!(admit_key_by_status(Some(s.state.as_str()), false).is_ok(), "{name}");
            } else {
                assert_eq!(s.state, backend, "{name}");
                assert_ne!(s.source, StatusSource::Derived, "{name}");
                assert_eq!(live.activity.state, ActivityState::Idle, "{name}");
                assert!(!caps.allows(AGENT_INTERRUPT), "{name}: {caps:?}");
                assert!(admit_key_by_status(Some(s.state.as_str()), false).is_err(), "{name}");
            }
        }
    }

    /// A reader that closes (nobody watches its conversation any more)
    /// takes the working its record derived with it: the terminal is
    /// published with the backend's word again at once, and Stop is not
    /// admitted. Before: the derived working stayed published, and Stop
    /// admitted, until some unrelated change.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_reader_that_closes_takes_its_derived_working_with_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s1.jsonl");
        let ts = "2026-12-07T09:36:00.000Z";
        append(&path, &[prompt("u1", ts, "build it"), call("a1", ts, "toolu_make", "make")]);
        record(dir.path(), "busy", STATUS_AT);
        let (engine, svc, id, env) = bound(dir.path(), "idle", false, Some(path)).await;
        svc.refresh_self_status(Some(env)).await;
        let (_w, q) = watch(&svc, "c_1").await;
        assert_eq!(published(&engine, &id).state, "working");
        q.close_with_reason("closed");
        svc.poll_tick().await;
        assert!(svc.inner.lock().unwrap().convs.get(&ConversationId::from("c_1")).is_some_and(|c| c.reader.is_none()), "the reader closed");
        let s = published(&engine, &id);
        assert_eq!((s.state.as_str(), s.source == StatusSource::Derived), ("idle", false));
        assert!(admit_key_by_status(Some(s.state.as_str()), false).is_err());
    }

    /// The same for a reader released to make room for a watch of another
    /// conversation (at most one reader here). Before: the derived working
    /// stayed published.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_reader_released_for_another_watch_takes_its_derived_working_with_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s1.jsonl");
        let ts = "2026-12-07T09:36:00.000Z";
        append(&path, &[prompt("u1", ts, "build it"), call("a1", ts, "toolu_make", "make")]);
        record(dir.path(), "busy", STATUS_AT);
        let (engine, svc, id, env) = bound_with(dir.path(), "idle", false, Some(path.clone()), 1).await;
        // Another conversation on the machine, bound to no terminal.
        let def = agents::find("claude").unwrap();
        let other = Conv { agent: def, session_id: "s2".into(), path: Some(path), parent: None, terminal: None, binding: None, reader: None, turn_runs: false, signed_out: false };
        svc.inner.lock().unwrap().convs.insert(ConversationId::from("c_2"), other);
        svc.refresh_self_status(Some(env)).await;
        let (_w, q) = watch(&svc, "c_1").await;
        assert_eq!(published(&engine, &id).state, "working");
        q.close_with_reason("closed");
        let _other = watch(&svc, "c_2").await;
        assert!(svc.inner.lock().unwrap().convs.get(&ConversationId::from("c_1")).is_some_and(|c| c.reader.is_none()), "the reader was released");
        let s = published(&engine, &id);
        assert_eq!((s.state.as_str(), s.source == StatusSource::Derived), ("idle", false));
    }
}

#[cfg(test)]
mod gate_command_tests {
    //! `Capabilities.gate_command`: the command holding a terminal's write
    //! gate, with the reason the intents are unavailable for.
    use super::*;

    fn caps(gate: Option<&Gate>) -> Capabilities {
        let c = Conv {
            agent: agents::find("claude").expect("claude"),
            session_id: "s1".into(),
            path: None,
            parent: None,
            terminal: Some("term-1".into()),
            binding: Some(BindingToken::from("bt_1")),
            reader: None,
            turn_runs: false,
            signed_out: false,
        };
        let t = Terminal {
            id: "term-1".into(),
            runtime_id: "rt-1".into(),
            lifecycle: yahui_protocol::catalog::Lifecycle::Live,
            parent_terminal_id: None,
            cwd: None,
            title: None,
            name: None,
            status: Some(TerminalStatus { state: "idle".into(), reason: None, source: StatusSource::ProgramReported, observed_at: "2026-01-01T00:00:00Z".into(), extra: Default::default() }),
            agent: None,
            active_conversation_id: None,
            chat_binding: ChatBinding::unavailable(0.into(), "no_agent"),
            write_gate: WriteGate::Free,
            conversation_title: None,
            transcript_state: TranscriptState::Unsupported,
            capabilities: Vec::new(),
            busy: None,
            launch: None,
            muted: false,
            revision: 0.into(),
            extra: Default::default(),
        };
        let rt = RuntimeView { runtime_id: "rt-1".into(), session: "main".into(), epoch: "e1".into(), live: true, capabilities: vec![AGENT_INPUT_CAPABILITY.into()], reverse: Default::default() };
        AgentService::capabilities_of(&c, Some(&t), Some(&rt), gate, None, None, false, false, None)
    }

    #[test]
    fn the_gate_command_is_named_with_either_gate_and_not_to_a_viewer() {
        let id = CommandId::from("cmd_other_device");
        let busy = caps(Some(&Gate::Command(id.clone())));
        assert_eq!(busy.unavailable.get(PROMPT_SUBMIT), Some(&UnavailableReason::InputBusy));
        assert_eq!(busy.gate_command, Some(id.clone()));
        let unknown = caps(Some(&Gate::Cleaning(id.clone())));
        assert_eq!(unknown.unavailable.get(PROMPT_SUBMIT), Some(&UnavailableReason::OutcomeUnknown));
        assert_eq!(unknown.gate_command, Some(id));
        // A device that may only view: the capabilities a view-only watch gets.
        assert_eq!(unknown.view_only().gate_command, None);
        // No gate: none named.
        let free = caps(None);
        assert!(free.allows(PROMPT_SUBMIT));
        assert_eq!(free.gate_command, None);
    }
}

#[cfg(test)]
mod delivery_tests {
    //! A message's admission and delivery against the fake backend (no
    //! process is started: the binding is set as the binder sets it): the
    //! sign-in fact at admission, the screen check just before the write,
    //! and the check between a paste and its submit key.
    use super::*;
    use crate::backend::AGENT_DRAFT_GUARD_CAPABILITY;
    use crate::engine::EngineConfig;
    use crate::fake::FakeBackend;
    use crate::ids::IdDeriver;
    use serde_json::{json, Value};

    /// A Claude Code screen from the reader's fixtures.
    fn claude_fixture(name: &str) -> String {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../yahui-agents/tests/fixtures/screens/claude").join(name);
        std::fs::read_to_string(p).unwrap()
    }

    struct Rig {
        _dir: tempfile::TempDir,
        fb: Arc<FakeBackend>,
        engine: Arc<Engine>,
        svc: Arc<AgentService>,
        id: TerminalId,
    }

    impl Rig {
        fn set_screen(&self, p: Value) {
            let mut p = p;
            p["session"] = json!("main");
            p["terminal_id"] = json!(self.engine.locate(IdKind::Terminal, self.id.as_str()).unwrap().1);
            self.fb.control("fake.set_screen", &p).unwrap().unwrap();
        }

        /// What was typed into the agent's terminal: (kind, text, key).
        fn typed(&self) -> Vec<(String, String, String)> {
            let log = self.fb.control("fake.input_log", &json!({})).unwrap().unwrap();
            log.as_array()
                .unwrap()
                .iter()
                .filter(|e| e["terminal"] == "term-1")
                .map(|e| (e["kind"].as_str().unwrap().to_owned(), e["text"].as_str().unwrap_or("").to_owned(), e["key"].as_str().unwrap_or("").to_owned()))
                .collect()
        }

        /// The admitted prompt `text` for the bound Claude Code.
        fn admitted(&self, text: &str) -> Admitted {
            let (rt, native) = self.engine.locate(IdKind::Terminal, self.id.as_str()).unwrap();
            let def = self.svc.inner.lock().unwrap().bindings.get(&self.id).unwrap().agent;
            Admitted {
                runtime_epoch: rt.epoch,
                process: self.svc.inner.lock().unwrap().bindings.get(&self.id).and_then(|b| b.process.clone()),
                terminal: self.id.clone(),
                session: rt.session,
                native,
                input: AgentInput::Prompt { text: text.into(), submit_key: "enter" },
                images: Vec::new(),
                answer: None,
                reader: def.screen,
                token: BindingToken::from("b_1"),
                setting: None,
                conversation: ConversationId::from("c_1"),
                def: AgentRef(def),
                message: true,
                steer: false,
                edit: None,
                force: false,
                verify: false,
            }
        }
    }

    /// The fake's `term-1` with `status`, its agent named by the backend
    /// when `named` (else Yahui's own identification, as for Claude Code
    /// from the native installer), bound to Claude Code's conversation
    /// `c_1`; its screen Claude Code's empty input box.
    async fn rig(status: &str, named: bool) -> Rig {
        rig_for("claude", status, named).await
    }

    /// An agy screen from the reader's fixtures.
    fn agy_fixture(name: &str) -> String {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../yahui-agents/tests/fixtures/screens/agy").join(name);
        std::fs::read_to_string(p).unwrap()
    }

    /// [`rig`] with agent `kind` bound; its files under the rig's own
    /// folder (agy) or the user's (Claude Code, as [`rig`] always had).
    async fn rig_for(kind: &str, status: &str, named: bool) -> Rig {
        let dir = tempfile::tempdir().unwrap();
        let fb = Arc::new(FakeBackend::open(None).unwrap());
        let backend: Arc<dyn Backend> = fb.clone();
        let engine = Engine::new(
            Arc::new(IdDeriver::new(&[3; 32], MachineId::from("m_t"))),
            backend,
            "c_test".into(),
            EngineConfig { min_refresh_interval: Duration::ZERO, watch_queue_bytes: 1 << 20, home: Some(dir.path().to_string_lossy().into_owned()) },
        );
        let mut p = json!({"session": "main", "terminal_id": "term-1", "status": status});
        if named {
            p["agent"] = json!(kind);
        }
        if kind != "claude" {
            p["cwd"] = json!(dir.path().to_string_lossy());
        }
        fb.control("fake.set_terminal", &p).unwrap().unwrap();
        engine.refresh_all().await;
        let cfg = if kind == "claude" {
            AgentConfig::default()
        } else {
            AgentConfig { env: Some(Env::from_home(dir.path())), unheld_file: Some(dir.path().join(UNHELD_FILE)), dismissed_file: Some(dir.path().join(DISMISSED_FILE)), ..AgentConfig::default() }
        };
        let svc = AgentService::new(engine.clone(), cfg);
        let id = engine
            .live_terminals()
            .into_iter()
            .find(|t| engine.locate(IdKind::Terminal, t.id.as_str()).is_some_and(|(_, n)| n == "term-1"))
            .expect("term-1")
            .id;
        let def = agents::find(kind).unwrap();
        {
            let mut inner = svc.inner.lock().unwrap();
            inner.bindings.insert(
                id.clone(),
                Bind {
                    agent: def,
                    process: Some(ProcessKey { pid: 4242, start: "Mon Dec 7 09:35:50 2026".into() }),
                    conversation: Some(ConversationId::from("c_1")),
                    token: Some(BindingToken::from("b_1")),
                    reason: "process_record",
                    revision: 1,
                    observed_at: String::new(),
                    moved: None,
                    detected: !named,
                    status: None,
                    times: ProcessTimes::default(),
                    shell_seen: None,
                    screen_holds: false,
                },
            );
            inner.convs.insert(
                ConversationId::from("c_1"),
                Conv { agent: def, session_id: "s1".into(), path: None, parent: None, terminal: Some(id.clone()), binding: Some(BindingToken::from("b_1")), reader: None, turn_runs: false, signed_out: false },
            );
        }
        engine.republish();
        let rig = Rig { _dir: dir, fb, engine, svc, id };
        let empty = if kind == "claude" { claude_fixture("idle-empty.ansi") } else { agy_fixture("idle-empty.ansi") };
        rig.set_screen(json!({"text": empty}));
        rig
    }

    fn reason(e: &ApiError) -> Option<String> {
        details_word(e)
    }

    impl Rig {
        /// The send's gate taken, as admission takes it.
        fn gate(&self, command: &str) -> CommandId {
            let id = CommandId::from(command);
            self.svc.inner.lock().unwrap().gates.insert(self.id.clone(), Gate::Command(id.clone()));
            id
        }

        /// Why the conversation's capabilities say a message cannot be
        /// sent now (what its next patch carries): the published terminal,
        /// the gate and the last screen read.
        fn submit_unavailable(&self) -> Option<UnavailableReason> {
            let t = self.engine.terminal(self.id.as_str());
            let rt = self.engine.locate(IdKind::Terminal, self.id.as_str()).map(|(rt, _)| rt);
            let inner = self.svc.inner.lock().unwrap();
            let c = inner.convs.get(&ConversationId::from("c_1")).unwrap();
            let caps = AgentService::capabilities_of(c, t.as_ref(), rt.as_ref(), inner.gates.get(&self.id), inner.screens.get(&self.id), None, false, false, None);
            caps.unavailable.get(PROMPT_SUBMIT).copied()
        }

        /// A screen read through `agent.screen` (recorded like any read).
        async fn screen_rpc(svc: Arc<AgentService>, id: TerminalId) {
            svc.screen(serde_json::from_value(json!({"machine_id": "m_t", "terminal_id": id.as_str()})).unwrap()).await.unwrap();
        }

        /// Waits until the terminal took `n` inputs.
        async fn typed_count(&self, n: usize) {
            for _ in 0..200 {
                if self.typed().len() >= n {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            panic!("{n} inputs not typed: {:?}", self.typed());
        }
    }

    /// The raw path: the box shows the message between its paste and the
    /// submit key, the read there lets the key go, and once the message is
    /// submitted and the gate opens, sending is not turned off for a draft:
    /// that text was Yahui's own. Before: the read between paste and key
    /// stayed recorded, and the capability said `draft_present` until the
    /// next read.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn yahuis_own_text_between_paste_and_key_is_no_draft_after_the_send() {
        let r = rig("idle", false).await;
        let empty = claude_fixture("idle-empty.ansi");
        r.set_screen(json!({"on_paste": claude_fixture("draft.ansi"), "after": empty, "on_key": {"key": "enter", "text": empty}}));
        let cmd = r.gate("cmd_1");
        r.svc.deliver_prompt(&r.admitted("hello")).await.unwrap();
        assert_eq!(r.typed(), [("paste".to_owned(), "hello".to_owned(), String::new()), ("key".to_owned(), String::new(), "enter".to_owned())]);
        assert_eq!(r.submit_unavailable(), Some(UnavailableReason::InputBusy));
        r.svc.finish(&r.id, &cmd, Delivered::Settled);
        assert_eq!(r.submit_unavailable(), None);
    }

    /// The backend's own prompt (Herdr's `agent.prompt`), with a screen
    /// read made while it writes: what that read showed in the box is not
    /// a draft once the gate opens. Before: `draft_present`.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_read_during_the_backends_prompt_is_no_draft_after_the_send() {
        let r = rig("idle", true).await;
        r.set_screen(json!({"after": claude_fixture("draft.ansi")}));
        let cmd = r.gate("cmd_1");
        r.fb.control("fake.hold", &json!({"kind": "agent.input"})).unwrap().unwrap();
        let (svc, adm) = (r.svc.clone(), r.admitted("hello"));
        let send = tokio::spawn(async move { svc.deliver_prompt(&adm).await });
        r.typed_count(1).await;
        Rig::screen_rpc(r.svc.clone(), r.id.clone()).await;
        assert_eq!(r.submit_unavailable(), Some(UnavailableReason::InputBusy));
        // Enter processed: the box is empty again.
        r.set_screen(json!({"text": claude_fixture("idle-empty.ansi")}));
        r.fb.control("fake.release", &json!({})).unwrap().unwrap();
        send.await.unwrap().unwrap();
        r.svc.finish(&r.id, &cmd, Delivered::Settled);
        assert_eq!(r.submit_unavailable(), None);
    }

    /// A read begun while the backend's prompt writes that is recorded
    /// only after the gate opened: its box is no draft either. Before:
    /// `draft_present` from the late read.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_read_begun_during_the_send_and_recorded_after_it_is_no_draft() {
        let r = rig("idle", true).await;
        r.set_screen(json!({"after": claude_fixture("draft.ansi")}));
        let cmd = r.gate("cmd_1");
        r.fb.control("fake.hold", &json!({"kind": "agent.input"})).unwrap().unwrap();
        let (svc, adm) = (r.svc.clone(), r.admitted("hello"));
        let send = tokio::spawn(async move { svc.deliver_prompt(&adm).await });
        r.typed_count(1).await;
        r.fb.control("fake.screen_delay", &json!({"session": "main", "terminal_id": "term-1", "ms": 300})).unwrap().unwrap();
        let late = tokio::spawn(Rig::screen_rpc(r.svc.clone(), r.id.clone()));
        tokio::time::sleep(Duration::from_millis(50)).await;
        r.set_screen(json!({"text": claude_fixture("idle-empty.ansi")}));
        r.fb.control("fake.release", &json!({})).unwrap().unwrap();
        send.await.unwrap().unwrap();
        r.svc.finish(&r.id, &cmd, Delivered::Settled);
        assert_eq!(r.submit_unavailable(), None);
        late.await.unwrap();
        assert_eq!(r.submit_unavailable(), None, "the late read");
        // The read after the prompt sees the user's own text as a draft.
        r.fb.control("fake.screen_delay", &json!({"session": "main", "terminal_id": "term-1", "ms": 0})).unwrap().unwrap();
        r.set_screen(json!({"text": claude_fixture("draft.ansi")}));
        r.svc.after_typed(&r.admitted("hello")).await;
        assert_eq!(r.submit_unavailable(), Some(UnavailableReason::DraftPresent));
    }

    /// A read begun after the gate opened, before the agent redrew its
    /// emptied box (the message still shown there), records no draft; the
    /// read made after every prompt is the first that does. Before: that
    /// read made the capability say `draft_present` at once.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_read_after_the_gate_opens_before_the_redraw_is_no_draft() {
        let r = rig("idle", true).await;
        // The box still shows the message after the prompt was written.
        r.set_screen(json!({"after": claude_fixture("draft.ansi")}));
        let cmd = r.gate("cmd_1");
        let adm = r.admitted("hello");
        r.svc.deliver_prompt(&adm).await.unwrap();
        r.svc.finish(&r.id, &cmd, Delivered::Settled);
        assert_eq!(r.submit_unavailable(), None);
        Rig::screen_rpc(r.svc.clone(), r.id.clone()).await;
        assert_eq!(r.submit_unavailable(), None, "a read before the post-send read");
        // The read after the prompt: text in the box now is the user's.
        r.svc.after_typed(&adm).await;
        assert_eq!(r.submit_unavailable(), Some(UnavailableReason::DraftPresent));
    }

    /// A message sent while Claude Code works is held, and its box then
    /// shows the held messages' placeholder. Read without styles
    /// (herdr-core's `terminal.read`), the read after the prompt records the
    /// empty box: sending stays on, and a further message is typed. Before:
    /// that read was a draft, so `draft_present` stood until Claude Code
    /// took the message, and the further message was refused.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_held_messages_placeholder_read_without_styles_is_no_draft() {
        let r = rig("working", true).await;
        let held = claude_fixture("queued-one.txt");
        assert!(!held.contains('\x1b'), "a read without styles");
        r.set_screen(json!({"text": claude_fixture("running-bash.txt"), "after": held}));
        let cmd = r.gate("cmd_1");
        let adm = r.admitted("Please also run the linter.");
        r.svc.deliver_prompt(&adm).await.unwrap();
        r.svc.finish(&r.id, &cmd, Delivered::Settled);
        r.svc.after_typed(&adm).await;
        assert_eq!(r.submit_unavailable(), None);
        // The next message goes in over the placeholder.
        let cmd = r.gate("cmd_2");
        r.svc.deliver_prompt(&r.admitted("Then list the changed files.")).await.unwrap();
        r.svc.finish(&r.id, &cmd, Delivered::Settled);
        assert_eq!(r.typed().len(), 2);
        assert_eq!(r.submit_unavailable(), None);
    }

    /// A draft in the box before anything is typed: refused with nothing
    /// typed, and the capability says `draft_present` once the gate opens.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_draft_before_typing_is_still_refused_and_shown() {
        for named in [true, false] {
            let r = rig("idle", named).await;
            r.set_screen(json!({"text": claude_fixture("draft.ansi")}));
            let cmd = r.gate("cmd_1");
            let e = r.svc.deliver_prompt(&r.admitted("hello")).await.unwrap_err();
            assert_eq!(e.code, ApiErrorCode::DraftConflict, "{named}");
            assert_eq!(reason(&e).as_deref(), Some("draft_present"), "{named}");
            assert!(r.typed().is_empty(), "{named}");
            r.svc.finish(&r.id, &cmd, Delivered::Settled);
            assert_eq!(r.submit_unavailable(), Some(UnavailableReason::DraftPresent), "{named}");
        }
    }

    /// A submit key that fails after the paste: `outcome_unknown`, and the
    /// gate holds (the text waits in the box).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_failed_submit_after_typing_keeps_the_outcome_unknown() {
        let r = rig("idle", false).await;
        r.set_screen(json!({"on_paste": claude_fixture("draft.ansi")}));
        r.fb.control("fake.input_fault", &json!({"code": "agent_blocked", "after": 1})).unwrap().unwrap();
        let cmd = r.gate("cmd_1");
        let e = r.svc.deliver_prompt(&r.admitted("hello")).await.unwrap_err();
        assert_eq!(e.code, ApiErrorCode::OutcomeUnknown, "{e:?}");
        assert_eq!(r.typed(), [("paste".to_owned(), "hello".to_owned(), String::new())]);
        r.svc.finish(&r.id, &cmd, Delivered::Unknown);
        assert_eq!(r.submit_unavailable(), Some(UnavailableReason::OutcomeUnknown));
    }

    /// Where the backend does not name the agent, the text goes as a paste
    /// of its own and the screen is read again before the submit key: a
    /// dialog that opened in between does not get the Enter. The text stays
    /// in the box (`outcome_unknown`, the gate holds for the user to look).
    /// Before: the text and Enter went in one go, into the dialog.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_dialog_that_opens_after_the_paste_gets_no_enter() {
        let r = rig("idle", false).await;
        r.set_screen(json!({"on_paste": claude_fixture("permission-bash.ansi")}));
        let e = r.svc.deliver_prompt(&r.admitted("hello")).await.unwrap_err();
        assert_eq!(e.code, ApiErrorCode::OutcomeUnknown, "{e:?}");
        assert_eq!(reason(&e).as_deref(), Some("request_pending"));
        let d = e.details.as_ref().unwrap();
        assert_eq!((d["failed_step"].as_str(), d["typed"].as_bool()), (Some("submit"), Some(true)));
        assert_eq!(r.typed(), [("paste".to_owned(), "hello".to_owned(), String::new())], "no submit key");

        // The box still shows it after the paste (a draft now): the key.
        let r = rig("idle", false).await;
        r.set_screen(json!({"on_paste": claude_fixture("draft.ansi")}));
        r.svc.deliver_prompt(&r.admitted("hello")).await.unwrap();
        assert_eq!(r.typed(), [("paste".to_owned(), "hello".to_owned(), String::new()), ("key".to_owned(), String::new(), "enter".to_owned())]);
    }

    /// Where the backend names the agent, the text goes with its own prompt
    /// (Herdr's `agent.prompt`), whose refusal of a blocked agent comes in
    /// the same step as its write; the fake refuses like Herdr.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_named_agent_gets_the_backends_guarded_prompt() {
        let r = rig("idle", true).await;
        r.svc.deliver_prompt(&r.admitted("hello")).await.unwrap();
        assert_eq!(r.typed(), [("prompt".to_owned(), "hello".to_owned(), "enter".to_owned())]);

        // Blocked by the backend while the box looks empty: refused, nothing typed.
        let r = rig("blocked", true).await;
        let e = r.svc.deliver_prompt(&r.admitted("hello")).await.unwrap_err();
        assert_eq!(reason(&e).as_deref(), Some("at_terminal_prompt"));
        assert!(r.typed().is_empty());
    }

    /// The screen check just before the write takes only positive evidence
    /// of an empty box: a screen the reader does not recognise refuses
    /// (also while the agent works), nothing is typed, and the page keeps
    /// the message with the reason (`screen_unknown`). Before: `working`
    /// let an unrecognised screen through.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_unrecognised_screen_refuses_whatever_the_status() {
        for status in ["working", "idle", "unknown"] {
            let r = rig(status, true).await;
            r.set_screen(json!({"text": "something the reader does not know\n"}));
            let e = r.svc.deliver_prompt(&r.admitted("hello")).await.unwrap_err();
            assert_eq!(reason(&e).as_deref(), Some("screen_unknown"), "{status}");
            assert_ne!(e.code, ApiErrorCode::OutcomeUnknown);
            assert!(r.typed().is_empty(), "{status}");
        }
        // A draft and a dialog: refused too, nothing typed.
        for (name, want) in [("draft.ansi", "draft_present"), ("permission-bash.ansi", "request_pending")] {
            let r = rig("working", true).await;
            r.set_screen(json!({"text": claude_fixture(name)}));
            let e = r.svc.deliver_prompt(&r.admitted("hello")).await.unwrap_err();
            assert_eq!(reason(&e).as_deref(), Some(want), "{name}");
            assert!(r.typed().is_empty(), "{name}");
        }
    }

    /// A runtime whose own input guards drafts (`agent.draft_guard`, as
    /// herdr-core's `terminal.send`) and gives plain-text screens: Codex's
    /// box with its placeholder reads as `Unreadable` (no styles) and the
    /// message is delivered; without the capability (Herdr) it is refused,
    /// and a dialog is refused with it too. Before: refused on herdr-core.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_backend_that_guards_drafts_takes_an_unreadable_box() {
        let foot = "\n  GPT-6-Luna low · ~/w\n  ← for agents · ? for shortcuts\n";
        let plain = format!("› Ask Codex to do anything\n{foot}");
        let codex = agents::find("codex").unwrap();
        assert_eq!(codex.screen.unwrap()(&yahui_agents::screen::Screen::from_text(&plain)).word(), "input_unreadable");
        let admitted = |r: &Rig| Admitted { reader: codex.screen, def: AgentRef(codex), ..r.admitted("hello") };
        let cap = |r: &Rig, name: &str, on: bool| {
            r.fb.control("fake.capability", &json!({"session": "main", "name": name, "on": on})).unwrap().unwrap();
            r.engine.republish();
        };

        // Herdr-shaped (no draft guard): refused, nothing typed.
        let r = rig("idle", true).await;
        r.set_screen(json!({"text": plain}));
        let e = r.svc.deliver_prompt(&admitted(&r)).await.unwrap_err();
        assert_eq!(reason(&e).as_deref(), Some("screen_unknown"));
        assert!(r.typed().is_empty());

        // herdr-core-shaped: the guard on, no paste of its own.
        let r = rig("idle", true).await;
        cap(&r, AGENT_DRAFT_GUARD_CAPABILITY, true);
        cap(&r, AGENT_PASTE_CAPABILITY, false);
        r.engine.refresh_all().await;
        r.set_screen(json!({"text": plain}));
        r.svc.deliver_prompt(&admitted(&r)).await.unwrap();
        assert_eq!(r.typed(), [("prompt".to_owned(), "hello".to_owned(), "enter".to_owned())]);
        // A dialog still refuses there.
        r.set_screen(json!({"text": claude_fixture("permission-bash.ansi")}));
        let e = r.svc.deliver_prompt(&r.admitted("again")).await.unwrap_err();
        assert_eq!(reason(&e).as_deref(), Some("request_pending"));
        assert_eq!(r.typed().len(), 1);
    }

    /// Admission refuses a message while the agent's records say it needs
    /// a sign-in, as the capability does, before the gate is taken; a stop
    /// keeps its own rule. Before: admitted, then refused later for
    /// another reason (or typed).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn admission_refuses_a_message_while_signed_out() {
        let r = rig("idle", true).await;
        r.svc.inner.lock().unwrap().convs.get_mut(&ConversationId::from("c_1")).unwrap().signed_out = true;
        let submit = |kind: &str, input: Value| -> CommandSubmitParams {
            serde_json::from_value(json!({
                "machine_id": "m_t", "command_id": "cmd_1", "kind": kind,
                "target": {"terminal_id": r.id.as_str()},
                "preconditions": {"conversation_id": "c_1", "binding_token": "b_1"},
                "input": input,
            }))
            .unwrap()
        };
        let p = submit(PROMPT_SUBMIT, json!({"text": "hello"}));
        let intent = AgentIntent::parse(&p.kind, &p.input).unwrap().unwrap();
        let e = r.svc.admit(&CommandId::from("cmd_1"), &p, &intent, None).await.err().expect("refused");
        assert_eq!(reason(&e).as_deref(), Some("signed_out"));
        assert!(r.svc.inner.lock().unwrap().gates.is_empty(), "no gate taken");
        assert!(r.typed().is_empty());
    }

    fn overridable(e: &ApiError) -> bool {
        may_send_anyway(e)
    }

    /// The submit params of an intent for the rig's binding (`token`).
    fn intent_params(r: &Rig, kind: &str, input: Value, token: &str) -> (CommandSubmitParams, AgentIntent) {
        let p: CommandSubmitParams = serde_json::from_value(json!({
            "machine_id": "m_t", "command_id": "cmd_1", "kind": kind,
            "target": {"terminal_id": r.id.as_str()},
            "preconditions": {"conversation_id": "c_1", "binding_token": token},
            "input": input,
        }))
        .unwrap();
        let intent = AgentIntent::parse(&p.kind, &p.input).unwrap().unwrap();
        (p, intent)
    }

    /// Send anyway (03.03 §9): a screen the reader does not recognise
    /// refuses a message with `overridable` and what the screen looked like
    /// (none of its text); the same message with `force` is pasted and its
    /// submit key pressed, not sent with the backend's own prompt (which
    /// refuses a blocked agent itself). Before: no `overridable`, no
    /// `diagnosis`, and `force` was ignored (refused again).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_prompt_on_an_unknown_screen_may_be_sent_anyway() {
        let r = rig("idle", true).await;
        r.set_screen(json!({"text": "Something new 0.174\n\n  >> type here secret\n"}));
        let e = r.svc.deliver_prompt(&r.admitted("hello")).await.unwrap_err();
        assert_eq!(reason(&e).as_deref(), Some("screen_unknown"));
        assert!(overridable(&e), "{e:?}");
        let d: ScreenDiagnosis = serde_json::from_value(e.details.as_ref().unwrap()[REFUSAL_DIAGNOSIS].clone()).unwrap();
        assert_eq!(d.screen_shape, "text / blank / text(>)");
        assert!(r.typed().is_empty());

        let forced = Admitted { force: true, ..r.admitted("hello") };
        r.svc.deliver_prompt(&forced).await.unwrap();
        assert_eq!(r.typed(), [("paste".to_owned(), "hello".to_owned(), String::new()), ("key".to_owned(), String::new(), "enter".to_owned())]);

        // A runtime that cannot paste without submitting (herdr-core): its
        // ordinary input, whose own guards stand.
        let r = rig("blocked", true).await;
        r.fb.control("fake.capability", &json!({"session": "main", "name": AGENT_PASTE_CAPABILITY, "on": false})).unwrap().unwrap();
        r.engine.refresh_all().await;
        r.set_screen(json!({"text": "Something new 0.174\n"}));
        let e = r.svc.deliver_prompt(&Admitted { force: true, ..r.admitted("hello") }).await.unwrap_err();
        assert!(!overridable(&e), "a backend's own refusal: {e:?}");
        assert!(r.typed().is_empty(), "the fake refuses a blocked agent's prompt like Herdr");
    }

    /// A message sent anyway over a draft is added to it: the text pasted
    /// after the draft and the submit key, nothing cleared. Unforced, the
    /// draft refuses with `overridable`. Before: refused again.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_prompt_sent_anyway_over_a_draft_is_added_to_it() {
        let r = rig("idle", true).await;
        r.set_screen(json!({"text": claude_fixture("draft.ansi")}));
        let e = r.svc.deliver_prompt(&r.admitted("hello")).await.unwrap_err();
        assert_eq!((reason(&e).as_deref(), overridable(&e)), (Some("draft_present"), true));
        assert!(e.details.as_ref().unwrap().get(REFUSAL_DIAGNOSIS).is_none(), "only an unknown screen is described");
        r.svc.deliver_prompt(&Admitted { force: true, ..r.admitted("hello") }).await.unwrap();
        assert_eq!(r.typed(), [("paste".to_owned(), "hello".to_owned(), String::new()), ("key".to_owned(), String::new(), "enter".to_owned())]);
    }

    /// `force` goes past Yahui's own reading only: a dialog Yahui reads
    /// (Enter would answer it), another binding, a text too large still
    /// refuse, saying they may not be sent anyway; a sign-in in the records
    /// does not hold a forced prompt back.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_forced_prompt_is_still_refused_for_what_may_not_be_overridden() {
        let r = rig("idle", true).await;
        r.set_screen(json!({"text": claude_fixture("permission-bash.ansi")}));
        let e = r.svc.deliver_prompt(&Admitted { force: true, ..r.admitted("hello") }).await.unwrap_err();
        assert_eq!((reason(&e).as_deref(), overridable(&e)), (Some("request_pending"), false));
        assert!(r.typed().is_empty());

        let r = rig("idle", true).await;
        let (p, intent) = intent_params(&r, PROMPT_SUBMIT, json!({"text": "hello", "force": true}), "b_other");
        let e = r.svc.admit(&CommandId::from("cmd_1"), &p, &intent, None).await.err().expect("refused");
        assert_eq!((reason(&e).as_deref(), overridable(&e)), (Some("binding_changed"), false));
        let big = "x".repeat(PROMPT_MAX_BYTES + 1);
        let (p, intent) = intent_params(&r, PROMPT_SUBMIT, json!({"text": big, "force": true}), "b_1");
        let e = r.svc.admit(&CommandId::from("cmd_1"), &p, &intent, None).await.err().expect("refused");
        assert_eq!((reason(&e).as_deref(), overridable(&e)), (Some("text_too_large"), false));
        assert!(r.svc.inner.lock().unwrap().gates.is_empty(), "no gate taken");

        // Signed out by the records: refused, may be sent anyway; forced, admitted.
        r.svc.inner.lock().unwrap().convs.get_mut(&ConversationId::from("c_1")).unwrap().signed_out = true;
        let (p, intent) = intent_params(&r, PROMPT_SUBMIT, json!({"text": "hello"}), "b_1");
        let e = r.svc.admit(&CommandId::from("cmd_1"), &p, &intent, None).await.err().expect("refused");
        assert_eq!((reason(&e).as_deref(), overridable(&e)), (Some("signed_out"), true));
        assert!(r.typed().is_empty());
    }

    /// The capabilities name `prompt.submit` as one that may be sent anyway
    /// while Send is off on Yahui's own reading (a draft), not for a dialog,
    /// and a device that may only view gets none. Before: never listed.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_capabilities_say_a_message_may_be_sent_anyway() {
        let r = rig("idle", true).await;
        let caps = |r: &Rig| {
            let t = r.engine.terminal(r.id.as_str());
            let rt = r.engine.locate(IdKind::Terminal, r.id.as_str()).map(|(rt, _)| rt);
            let inner = r.svc.inner.lock().unwrap();
            let c = inner.convs.get(&ConversationId::from("c_1")).unwrap();
            AgentService::capabilities_of(c, t.as_ref(), rt.as_ref(), inner.gates.get(&r.id), inner.screens.get(&r.id), None, false, false, None)
        };
        Rig::screen_rpc(r.svc.clone(), r.id.clone()).await;
        assert!(caps(&r).overridable.is_empty(), "Send is on");
        r.set_screen(json!({"text": claude_fixture("draft.ansi")}));
        Rig::screen_rpc(r.svc.clone(), r.id.clone()).await;
        let c = caps(&r);
        assert_eq!(c.unavailable.get(PROMPT_SUBMIT), Some(&UnavailableReason::DraftPresent));
        assert_eq!(c.overridable, [PROMPT_SUBMIT]);
        assert!(c.may_force(PROMPT_SUBMIT));
        assert!(c.view_only().overridable.is_empty(), "a viewer gets none");
        r.set_screen(json!({"text": claude_fixture("permission-bash.ansi")}));
        Rig::screen_rpc(r.svc.clone(), r.id.clone()).await;
        let c = caps(&r);
        assert_eq!(c.unavailable.get(PROMPT_SUBMIT), Some(&UnavailableReason::RequestPending));
        assert!(c.overridable.is_empty());
    }

    /// A new watch of a conversation whose question form is already open
    /// while the backend says `done` (seen with Herdr in narrow panes): the
    /// first snapshot carries the form as an answerable request, read under
    /// the status the terminal has. The record's main turn runs (the
    /// AskUserQuestion call has no result), and the terminal stays `done`:
    /// the correction to working needs the agent's own status to say it
    /// works, which it never says in a dialog (no process record is read
    /// here). Before: the screen read for the snapshot was kept under
    /// `done`, the snapshot left it out under `working`, and the request
    /// came with the next screen read.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_form_open_while_the_backend_says_done_is_in_the_first_snapshot() {
        let r = rig("done", true).await;
        let ts = "2026-01-01T00:00:00.000Z";
        let q = |text: &str, header: &str, opts: [(&str, &str); 2]| {
            json!({"question": text, "header": header, "multiSelect": false,
                   "options": opts.iter().map(|(l, d)| json!({"label": l, "description": d})).collect::<Vec<_>>()})
        };
        let lines = [
            json!({"type": "user", "uuid": "u1", "sessionId": "s1", "timestamp": ts, "cwd": "/w",
                   "message": {"role": "user", "content": "Add a --verbose flag to the demo CLI"}}),
            json!({"type": "assistant", "uuid": "a1", "parentUuid": "u1", "sessionId": "s1", "timestamp": ts, "requestId": "req-1",
                   "message": {"id": "msg-1", "model": "model-x", "role": "assistant", "stop_reason": "tool_use", "content": [
                       {"type": "tool_use", "id": "toolu_ask2", "name": "AskUserQuestion", "input": {"questions": [
                           q("Where should verbose output go?", "Output", [("stderr", "Keeps stdout clean for pipes"), ("stdout", "Mixed with the normal output")]),
                           q("Should -v repeat for more detail?", "Levels", [("No, one level", "Only -v"), ("Yes, -vv adds debug output", "-v for steps, -vv for debug output")]),
                       ]}}]}}),
        ];
        let path = r._dir.path().join("s1.jsonl");
        std::fs::write(&path, lines.iter().map(Value::to_string).collect::<Vec<_>>().join("\n") + "\n").unwrap();
        r.svc.inner.lock().unwrap().convs.get_mut(&ConversationId::from("c_1")).unwrap().path = Some(path);
        let form = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../yahui-testrun/data/screens/claude/ask2-1.txt");
        r.set_screen(json!({"text": std::fs::read_to_string(form).unwrap()}));
        assert_eq!(r.engine.terminal(r.id.as_str()).and_then(|t| t.status).map(|s| s.state).as_deref(), Some("done"));

        let p: AgentWatchParams = serde_json::from_value(json!({"machine_id": "m_t", "conversation_id": "c_1"})).unwrap();
        let (w, _q) = r.svc.watch(p, Arc::new(tokio::sync::Notify::new()), false).await.unwrap();
        let s = r.engine.terminal(r.id.as_str()).and_then(|t| t.status).unwrap();
        assert_eq!((s.state.as_str(), s.source == StatusSource::Derived), ("done", false));
        let live = w.snapshot.live.expect("live");
        assert_eq!(live.activity.state, ActivityState::Idle);
        assert_eq!(live.requests.len(), 1, "{live:?}");
        let req = &live.requests[0];
        assert_eq!((req.unavailable.clone(), req.answer_by.clone()), (None, Some(AnswerBy::Questions)), "{req:?}");
        assert!(req.tool_call.is_some(), "{req:?}");
    }

    /// A question dialog drawn in a way Claude Code's reader does not know
    /// (hand-written): no input box and no key hint row it reads.
    const UNREAD_FORM: &str = "\n  ◇ Colour\n\n  Which colour should the banner use?\n\n  ▸ Red    Warm\n    Green  Calm\n\n  ⏎ pick · ⌫ back\n";

    /// Claude Code's records of a turn whose answer so far is one
    /// AskUserQuestion call (`toolu_q`) asking `questions` (hand-written);
    /// `call: false`: the prompt alone (the call not written yet).
    fn asks(questions: Value, call: bool) -> Vec<Value> {
        let ts = "2026-01-01T00:00:00.000Z";
        let mut lines = vec![json!({"type": "user", "uuid": "u1", "sessionId": "s1", "timestamp": ts, "cwd": "/w",
                                    "message": {"role": "user", "content": "Pick a banner colour with me"}})];
        if call {
            lines.push(asked_call(questions));
        }
        lines
    }

    fn asked_call(questions: Value) -> Value {
        json!({"type": "assistant", "uuid": "a1", "parentUuid": "u1", "sessionId": "s1", "timestamp": "2026-01-01T00:00:01.000Z", "requestId": "req-1",
               "message": {"id": "msg-1", "model": "model-x", "role": "assistant", "stop_reason": "tool_use", "content": [
                   {"type": "tool_use", "id": "toolu_q", "name": "AskUserQuestion", "input": {"questions": questions}}]}})
    }

    fn one_question() -> Value {
        json!([{"question": "Which colour should the banner use?", "header": "Colour", "multiSelect": false,
                "options": [{"label": "Red", "description": "Warm"}, {"label": "Green", "description": "Calm"}]}])
    }

    /// The two questions of Test Run's `ask2` screens (`ask2-1.txt`).
    fn two_questions() -> Value {
        let q = |text: &str, header: &str, opts: [(&str, &str); 2]| {
            json!({"question": text, "header": header, "multiSelect": false,
                   "options": opts.iter().map(|(l, d)| json!({"label": l, "description": d})).collect::<Vec<_>>()})
        };
        json!([
            q("Where should verbose output go?", "Output", [("stderr", "Keeps stdout clean for pipes"), ("stdout", "Mixed with the normal output")]),
            q("Should -v repeat for more detail?", "Levels", [("No, one level", "Only -v"), ("Yes, -vv adds debug output", "-v for steps, -vv for debug output")]),
        ])
    }

    /// The call's result: answered in the terminal.
    fn answered() -> Value {
        json!({"type": "user", "uuid": "r1", "parentUuid": "a1", "sessionId": "s1", "timestamp": "2026-01-01T00:00:09.000Z",
               "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "toolu_q",
                   "content": "User has answered your questions: \"Which colour should the banner use?\"=\"Green\"."}]},
               "toolUseResult": {"answers": {"Which colour should the banner use?": "Green"}}})
    }

    impl Rig {
        /// The bound conversation's record: `lines` written to it.
        fn record(&self, lines: &[Value]) -> std::path::PathBuf {
            let path = self._dir.path().join("s1.jsonl");
            super::sub_agent_tests::append(&path, lines);
            self.svc.inner.lock().unwrap().convs.get_mut(&ConversationId::from("c_1")).unwrap().path = Some(path.clone());
            path
        }

        async fn watch(&self) -> (AgentWatchResult, Arc<WatchQueue>) {
            let p: AgentWatchParams = serde_json::from_value(json!({"machine_id": "m_t", "conversation_id": "c_1"})).unwrap();
            self.svc.watch(p, Arc::new(tokio::sync::Notify::new()), false).await.unwrap()
        }

        /// One poll of the conversation, as the poller makes it: its live
        /// state and capabilities after it.
        fn poll(&self) -> (LiveState, Capabilities) {
            let id = ConversationId::from("c_1");
            let reader = self.svc.inner.lock().unwrap().convs.get(&id).and_then(|c| c.reader.clone()).expect("its reader");
            let mut rd = reader.lock().unwrap();
            self.svc.advance(&id, &mut rd);
            (rd.live.clone().expect("live"), rd.capabilities.clone())
        }

        /// The fake's terminal status set to `status`, as the backend
        /// reports a change.
        async fn status(&self, status: &str) {
            self.fb.control("fake.set_terminal", &json!({"session": "main", "terminal_id": "term-1", "agent": "claude", "status": status})).unwrap().unwrap();
            self.engine.reread("main").await;
        }
    }

    /// The terminal waits at a prompt the reader does not know, and the
    /// record's turn has one open question call: the question is one
    /// request, from the record, answered in the terminal (no keys: an
    /// answer naming it is refused before any). Its result in the record
    /// ends it. Before: no request, only `at_terminal_prompt`.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_question_only_the_record_shows_is_a_card_answered_in_the_terminal() {
        assert!(matches!(yahui_agents::screen::claude::read(&yahui_agents::screen::Screen::from_text(UNREAD_FORM)), ScreenState::Unknown { .. }));
        let r = rig("blocked", true).await;
        let path = r.record(&asks(one_question(), true));
        r.set_screen(json!({"text": UNREAD_FORM}));
        let (w, _q) = r.watch().await;
        let live = w.snapshot.live.expect("live");
        let [req] = live.requests.as_slice() else { panic!("one request: {live:?}") };
        assert_eq!(
            (req.kind.clone(), req.unavailable, req.unavailable_detail.as_deref(), req.answer_by.clone(), req.types_text, req.blocking),
            (RequestKind::Question, Some(UnavailableReason::AnswerInTerminal), Some("unknown_dialog"), None, None, Some(true))
        );
        let [q] = req.questions.as_slice() else { panic!("{req:?}") };
        assert_eq!((q.text.as_str(), q.header.as_deref()), ("Which colour should the banner use?", Some("Colour")));
        let options: Vec<(&str, &str, Option<&str>)> = req.options.iter().map(|o| (o.id.as_str(), o.label.as_str(), o.description.as_deref())).collect();
        assert_eq!(options, [("q0o0", "Red", Some("Warm")), ("q0o1", "Green", Some("Calm"))]);
        assert_eq!(q.options.iter().map(|o| o.id.as_str()).collect::<Vec<_>>(), ["q0o0", "q0o1"], "the card's options are the question's");
        assert!(req.tool_call.is_some(), "{req:?}");
        let caps = &w.snapshot.capabilities;
        assert_eq!(caps.unavailable.get(PROMPT_SUBMIT), Some(&UnavailableReason::AtTerminalPrompt));
        assert_eq!(caps.unavailable.get(REQUEST_ANSWER), Some(&UnavailableReason::AnswerInTerminal));
        assert!(!caps.allows(REQUEST_ANSWER));

        // Nothing answers it: an answer naming it presses no key (its rows
        // are not numbered: answered in the terminal).
        let mut adm = r.admitted("");
        adm.message = false;
        adm.answer = Some(RequestAnswer { request_id: req.id.clone(), option_id: OptionId::from("q0o1"), text: None, answers: Vec::new() });
        let e = r.svc.answer(&adm).await.unwrap_err();
        assert_eq!(reason(&e).as_deref(), Some("answer_in_terminal"));
        assert!(r.typed().is_empty(), "{:?}", r.typed());

        // Read and polled again: the same request.
        Rig::screen_rpc(r.svc.clone(), r.id.clone()).await;
        let (live, _) = r.poll();
        assert_eq!(live.requests, vec![req.clone()]);

        // Answered in the terminal: the record's result ends it, whatever
        // the screen and the status still show.
        super::sub_agent_tests::append(&path, &[answered()]);
        let (live, caps) = r.poll();
        assert!(live.requests.is_empty(), "{:?}", live.requests);
        assert_eq!(caps.unavailable.get(REQUEST_ANSWER), None);
        assert_eq!(caps.unavailable.get(PROMPT_SUBMIT), Some(&UnavailableReason::AtTerminalPrompt));
    }

    /// The same question under a picker the reader does not know, whose
    /// numbered rows are the question's options (hand-written: another
    /// header and hint row than any release observed).
    const NUMBERED_FORM: &str = "────────────────────────────────────────────────────────────\n  Question · Colour\n\n  Which colour should the banner use?\n\n  ❯ 1. Red\n       Warm\n    2. Green\n       Calm\n    3. Type something else\n\n  Press a number to choose, Esc to cancel\n";

    /// The answer `option` to the request `req`, admitted.
    fn answer_to(r: &Rig, req: &RequestId, option: &str) -> Admitted {
        let mut adm = r.admitted("");
        adm.message = false;
        adm.answer = Some(RequestAnswer { request_id: req.clone(), option_id: OptionId::from(option), text: None, answers: Vec::new() });
        adm
    }

    /// Answers `option` while the record is polled; once its number key was
    /// typed, `result` (the call's result as Claude Code writes it) is
    /// written to the record.
    async fn answer_with_record(r: &Rig, path: &std::path::Path, adm: Admitted, result: Value) -> Result<AnswerResult, ApiError> {
        let svc = r.svc.clone();
        let task = tokio::spawn(async move { svc.answer(&adm).await });
        let mut written = false;
        while !task.is_finished() {
            tokio::time::sleep(Duration::from_millis(50)).await;
            if !written && !r.typed().is_empty() {
                super::sub_agent_tests::append(path, &[result.clone()]);
                written = true;
            }
            r.poll();
        }
        task.await.unwrap()
    }

    /// Where the screen shows the record's question as numbered rows, the
    /// question only the record shows is answered from Yahui by the
    /// option's number key, confirmed when the record shows that option.
    /// Text is refused before any key. Before: answered in the terminal
    /// (`unknown_dialog`), an answer refused `dialog_unreadable`.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_question_only_the_record_shows_is_answered_by_its_rows_number() {
        let r = rig("blocked", true).await;
        let path = r.record(&asks(one_question(), true));
        r.set_screen(json!({"text": NUMBERED_FORM}));
        let (w, _q) = r.watch().await;
        let live = w.snapshot.live.expect("live");
        let [req] = live.requests.as_slice() else { panic!("one request: {live:?}") };
        assert_eq!((req.unavailable, req.unavailable_detail.as_deref(), req.answer_by.clone()), (None, None, None), "{req:?}");
        assert_eq!(req.options.iter().map(|o| o.id.as_str()).collect::<Vec<_>>(), ["q0o0", "q0o1"]);
        assert!(w.snapshot.capabilities.allows(REQUEST_ANSWER));

        let mut adm = answer_to(&r, &req.id, "q0o1");
        adm.answer.as_mut().unwrap().text = Some("teal".into());
        assert_eq!(reason(&r.svc.answer(&adm).await.unwrap_err()).as_deref(), Some("text_unsupported"));
        assert!(r.typed().is_empty(), "{:?}", r.typed());

        let out = answer_with_record(&r, &path, answer_to(&r, &req.id, "q0o1"), answered()).await.unwrap();
        assert_eq!((out.outcome, out.reason, out.confirmed), (AnswerOutcome::Sent, None, Some(true)));
        assert_eq!(r.typed(), vec![("key".to_owned(), String::new(), "2".to_owned())]);
        let (live, _) = r.poll();
        assert!(live.requests.is_empty(), "{:?}", live.requests);
    }

    /// The record shows another answer than the one chosen (a wrong row
    /// taken): sent, not confirmed, `answer_differs`. Rows that are not the
    /// question's options: answered in the terminal, no key.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_answer_by_number_the_record_does_not_show_is_reported() {
        let r = rig("blocked", true).await;
        let path = r.record(&asks(one_question(), true));
        r.set_screen(json!({"text": NUMBERED_FORM.replace("2. Green", "2. Teal")}));
        let (w, _q) = r.watch().await;
        let live = w.snapshot.live.expect("live");
        let [req] = live.requests.as_slice() else { panic!("one request: {live:?}") };
        assert_eq!(req.unavailable_detail.as_deref(), Some("unknown_dialog"));
        assert_eq!(reason(&r.svc.answer(&answer_to(&r, &req.id, "q0o0")).await.unwrap_err()).as_deref(), Some("answer_in_terminal"));
        assert!(r.typed().is_empty(), "{:?}", r.typed());

        r.set_screen(json!({"text": NUMBERED_FORM}));
        Rig::screen_rpc(r.svc.clone(), r.id.clone()).await;
        let (live, _) = r.poll();
        let [req] = live.requests.as_slice() else { panic!("one request: {live:?}") };
        assert_eq!(req.unavailable, None);
        let out = answer_with_record(&r, &path, answer_to(&r, &req.id, "q0o0"), answered()).await.unwrap();
        assert_eq!((out.outcome, out.reason, out.confirmed), (AnswerOutcome::Sent, Some(NotSentReason::AnswerDiffers), Some(false)));
        assert_eq!(r.typed(), vec![("key".to_owned(), String::new(), "1".to_owned())]);
    }

    /// While the screen shows the form as the reader knows it, its request
    /// is the only one; read as unknown again, the record's card comes back
    /// with the same id. Several questions: each from the record, and no
    /// options of the card's own. A dialog of a kind the reader does not
    /// know gives way to the card; a dialog it knows does not. Before: no
    /// card; the dialog of unknown kind was a request of kind `other`.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_dialog_the_reader_knows_is_the_only_request_for_its_call() {
        let r = rig("blocked", true).await;
        r.record(&asks(two_questions(), true));
        r.set_screen(json!({"text": UNREAD_FORM}));
        let (w, _q) = r.watch().await;
        let live = w.snapshot.live.expect("live");
        let [card] = live.requests.as_slice() else { panic!("one request: {live:?}") };
        assert_eq!((card.unavailable_detail.as_deref(), card.answer_by.clone()), (Some("unknown_dialog"), None));
        assert_eq!(card.questions.iter().map(|q| q.header.as_deref().unwrap()).collect::<Vec<_>>(), ["Output", "Levels"]);
        assert!(card.options.is_empty(), "{card:?}");

        let form = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../yahui-testrun/data/screens/claude/ask2-1.txt");
        r.set_screen(json!({"text": std::fs::read_to_string(form).unwrap()}));
        Rig::screen_rpc(r.svc.clone(), r.id.clone()).await;
        let (live, caps) = r.poll();
        let [req] = live.requests.as_slice() else { panic!("one request: {:?}", live.requests) };
        assert_eq!((req.unavailable, req.answer_by.clone()), (None, Some(AnswerBy::Questions)), "{req:?}");
        assert_ne!(req.id, card.id);
        assert!(caps.allows(REQUEST_ANSWER));
        assert_eq!(caps.unavailable.get(PROMPT_SUBMIT), Some(&UnavailableReason::RequestPending));

        r.set_screen(json!({"text": UNREAD_FORM}));
        Rig::screen_rpc(r.svc.clone(), r.id.clone()).await;
        let (live, _) = r.poll();
        assert_eq!(live.requests, vec![card.clone()]);

        // A dialog of a kind the reader does not know: the card in its
        // place. One it knows (here one answered by its options): its own.
        let token = BindingToken::from("b_1");
        let other = |unknown: bool| yahui_agents::screen::Dialog {
            requester: None,
            kind: yahui_agents::screen::DialogKind::Other,
            title: "Banner".into(),
            question: Some("Which one?".into()),
            subject: Vec::new(),
            options: ["Red", "Green"]
                .iter()
                .map(|l| yahui_agents::screen::ShownOption { label: (*l).into(), digit: None, key: None, description: None, takes_text: false, ends_agent: false, ..Default::default() })
                .collect(),
            selected: Some(0),
            chosen: None,
            on_submit: false,
            confirm: yahui_agents::screen::Confirm::Enter,
            horizontal: false,
            esc: yahui_agents::screen::EscMeaning::Unknown,
            progress: None,
            answer_in_terminal: unknown.then_some("unknown_dialog"),
            opens_with: None,
            input_below: None,
            pages: None,
            form: None,
            ends: None,
        };
        r.svc.observe(&r.id, Some(&token), ScreenState::Dialog { dialog: other(true) }, screen::WriteMark::default(), Some("blocked".into()), 0);
        let (live, caps) = r.poll();
        assert_eq!(live.requests, vec![card.clone()]);
        assert_eq!(caps.unavailable.get(REQUEST_ANSWER), Some(&UnavailableReason::AnswerInTerminal));
        assert_eq!(caps.unavailable.get(PROMPT_SUBMIT), Some(&UnavailableReason::RequestPending), "under a dialog: as before");
        r.svc.observe(&r.id, Some(&token), ScreenState::Dialog { dialog: other(false) }, screen::WriteMark::default(), Some("blocked".into()), 0);
        let (live, _) = r.poll();
        let [req] = live.requests.as_slice() else { panic!("one request: {:?}", live.requests) };
        assert_eq!((req.kind.clone(), req.unavailable), (RequestKind::Other, None));
    }

    /// A form's countdown gives its request one deadline: the same over
    /// reads of 19, 18 and 17 s, moved when it starts again, the id the
    /// same before the countdown shows and while it runs. Before: no
    /// deadline at all.
    #[tokio::test]
    async fn a_counting_forms_request_has_one_steady_deadline() {
        let r = rig("blocked", true).await;
        let form = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../yahui-agents/tests/fixtures/screens/claude/question-timeout.txt")).unwrap();
        let read = |secs: Option<u32>| {
            let text = match secs {
                Some(n) => form.replace("auto-continue in 5s", &format!("auto-continue in {n}s")),
                None => form.lines().filter(|l| !l.contains("auto-continue")).collect::<Vec<_>>().join("\n"),
            };
            r.set_screen(json!({"text": text}));
        };
        let (w, _q) = r.watch().await;
        let _ = w;
        let mut seen = Vec::new();
        for secs in [None, Some(19), Some(18), Some(17), Some(30)] {
            read(secs);
            Rig::screen_rpc(r.svc.clone(), r.id.clone()).await;
            let (live, _) = r.poll();
            let [req] = live.requests.as_slice() else { panic!("one request: {:?}", live.requests) };
            seen.push((req.id.clone(), req.deadline.clone(), req.default_option.clone()));
        }
        assert!(seen.iter().all(|(id, _, _)| *id == seen[0].0), "{seen:?}");
        assert!(seen.iter().all(|(_, _, d)| d.is_none()), "nothing is chosen at the end: {seen:?}");
        assert_eq!(seen[0].1, None);
        assert!(seen[1].1.is_some());
        assert_eq!((seen[2].1.clone(), seen[3].1.clone()), (seen[1].1.clone(), seen[1].1.clone()));
        assert_ne!(seen[4].1, seen[1].1, "a countdown that starts again moves it");
    }

    /// omp's form counting down, its ask call open in a record that is read
    /// again between the screen reads (as every poll reads it): one request,
    /// about the call, its id the same before the countdown shows and while
    /// it runs, one deadline over reads of 19, 18 and 17 s, moved by a
    /// restart, the recommended option as what is taken then, and a message
    /// refused throughout. Before the reader took the countdown: no
    /// deadline. Reading the record again between the reads keeps it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn omps_counting_form_keeps_one_deadline_while_its_record_is_read() {
        let r = rig_for("omp", "blocked", true).await;
        let fixture = |name: &str| std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../yahui-agents/tests/fixtures/screens/omp").join(format!("{name}.txt"))).unwrap();
        let (plain, counting) = (fixture("ask-timeout-none"), fixture("ask-timeout-14s"));
        let form = "<form><fieldset><legend>Pick a shape</legend><label><input type=\"radio\" name=\"shape\" value=\"Circle\"> Circle</label><label><input type=\"radio\" name=\"shape\" value=\"Square\" checked> Square (recommended)</label></fieldset></form>";
        let path = r.record(&[
            json!({"type": "session", "version": 3, "id": "s1", "timestamp": "2026-01-01T00:00:00.000Z", "cwd": "/w"}),
            json!({"type": "message", "id": "u1", "parentId": null, "timestamp": "2026-01-01T00:00:01.000Z",
                   "message": {"role": "user", "content": [{"type": "text", "text": "Ask me to pick a shape."}], "timestamp": 1}}),
            json!({"type": "message", "id": "a1", "parentId": "u1", "timestamp": "2026-01-01T00:00:02.000Z",
                   "message": {"role": "assistant", "content": [{"type": "toolCall", "id": "c1", "name": "ask", "arguments": {"html": form}}],
                               "provider": "p", "model": "m", "usage": {"input": 1, "output": 1, "totalTokens": 2}, "stopReason": "toolUse", "timestamp": 2}}),
        ]);
        let (_w, _q) = r.watch().await;
        let mut seen = Vec::new();
        for (k, secs) in [None, Some(19), Some(18), Some(17), Some(30)].into_iter().enumerate() {
            let text = match secs {
                Some(n) => counting.replace("Ask (14s)", &format!("Ask ({n}s)")),
                None => plain.clone(),
            };
            r.set_screen(json!({"text": text}));
            Rig::screen_rpc(r.svc.clone(), r.id.clone()).await;
            // A line the agent adds: the record read again before the build.
            let parent = if k == 0 { "a1".to_owned() } else { format!("t{}", k - 1) };
            super::sub_agent_tests::append(&path, &[json!({"type": "thinking_level_change", "id": format!("t{k}"), "parentId": parent, "timestamp": "2026-01-01T00:00:03.000Z", "thinkingLevel": if k % 2 == 0 { "high" } else { "low" }})]);
            let (live, caps) = r.poll();
            let [req] = live.requests.as_slice() else { panic!("one request: {:?}", live.requests) };
            assert_eq!(caps.unavailable.get(PROMPT_SUBMIT), Some(&UnavailableReason::RequestPending), "{secs:?}");
            seen.push((req.id.clone(), req.deadline.clone(), req.default_option.as_ref().map(|o| o.as_str().to_owned()), req.tool_call.as_ref().map(|t| t.as_str().to_owned())));
        }
        assert!(seen.iter().all(|(id, _, _, call)| *id == seen[0].0 && call.as_deref() == Some("t:c1")), "{seen:?}");
        assert_eq!((seen[0].1.clone(), seen[0].2.clone()), (None, None), "no countdown shown yet");
        assert!(seen[1].1.is_some(), "{seen:?}");
        assert_eq!((seen[2].1.clone(), seen[3].1.clone()), (seen[1].1.clone(), seen[1].1.clone()), "{seen:?}");
        assert_ne!(seen[4].1, seen[1].1, "a countdown that starts again moves it");
        assert!(seen[1..].iter().all(|(_, _, d, _)| d.as_deref() == Some("q1.o2")), "{seen:?}");
    }

    /// No card while the terminal does not wait at a prompt, once the
    /// bound process no longer holds the conversation (it ended), or for a
    /// call of a turn begun before the bound process started (left open by
    /// a process that ended). Before the binding and turn checks: a card
    /// for a call nobody will answer.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn no_card_unless_the_bound_process_waits_on_the_call() {
        // The status says the agent takes input: no card.
        let r = rig("idle", true).await;
        r.record(&asks(one_question(), true));
        r.set_screen(json!({"text": UNREAD_FORM}));
        let (w, _q) = r.watch().await;
        assert!(w.snapshot.live.expect("live").requests.is_empty());

        // The process ends: the binding no longer names the conversation
        // (as when its probe finds the process gone).
        let r = rig("blocked", true).await;
        r.record(&asks(one_question(), true));
        r.set_screen(json!({"text": UNREAD_FORM}));
        let (w, _q) = r.watch().await;
        assert_eq!(w.snapshot.live.expect("live").requests.len(), 1);
        {
            let mut inner = r.svc.inner.lock().unwrap();
            let b = inner.bindings.get_mut(&r.id).unwrap();
            b.token = None;
            b.conversation = None;
            b.process = None;
        }
        let (live, caps) = r.poll();
        assert!(live.requests.is_empty(), "{:?}", live.requests);
        assert_eq!(caps.unavailable.get(REQUEST_ANSWER), None);

        // A process bound after the turn began (the session resumed in a
        // new process): the call was left open by the one before.
        let r = rig("blocked", true).await;
        r.record(&asks(one_question(), true));
        r.set_screen(json!({"text": UNREAD_FORM}));
        r.svc.inner.lock().unwrap().bindings.get_mut(&r.id).unwrap().times.started_at = agents::unix_ms_from_rfc3339("2026-01-01T00:05:00.000Z");
        let (w, _q) = r.watch().await;
        assert!(w.snapshot.live.expect("live").requests.is_empty());
    }

    /// The record and the screen can lag each other: a call written after
    /// the screen was read gives the card at the next poll; a status that
    /// turned `blocked` gives it once a read under that status shows no
    /// dialog the reader knows.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_card_follows_the_later_of_the_record_and_the_screen() {
        let r = rig("blocked", true).await;
        let path = r.record(&asks(one_question(), false));
        r.set_screen(json!({"text": UNREAD_FORM}));
        let (w, _q) = r.watch().await;
        assert!(w.snapshot.live.expect("live").requests.is_empty());
        super::sub_agent_tests::append(&path, &[asked_call(one_question())]);
        let (live, _) = r.poll();
        assert_eq!(live.requests.len(), 1, "{:?}", live.requests);

        // The call in the record while the agent still works; then the
        // status turns `blocked` before the screen is read again.
        let r = rig("working", true).await;
        r.record(&asks(one_question(), true));
        let (w, _q) = r.watch().await;
        assert!(w.snapshot.live.expect("live").requests.is_empty());
        r.set_screen(json!({"text": UNREAD_FORM}));
        r.status("blocked").await;
        let (live, _) = r.poll();
        assert!(live.requests.is_empty(), "no read under `blocked` yet: {:?}", live.requests);
        Rig::screen_rpc(r.svc.clone(), r.id.clone()).await;
        let (live, _) = r.poll();
        assert_eq!(live.requests.len(), 1, "{:?}", live.requests);
    }

    /// agy's model switch (`setting.set`) from an empty input box, as typed
    /// into the terminal: `/model` exactly as written, Enter, and the
    /// search text only after a read shows the picker, as literal
    /// characters. Before: `/model ` (the space typed after a bare
    /// command), which opens agy's argument completions; their Enter put a
    /// model into the box as a draft and the picker never opened. And the
    /// search text was a bracketed paste, which agy's search box ignores.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn agy_model_switch_types_the_opener_as_written_and_searches_in_the_open_picker() {
        use yahui_protocol::agent::{SettingCategory, SettingSet};
        let r = rig_for("agy", "idle", false).await;
        let model = "router/codex/gpt-6-luna:medium";
        // agy's catalog as its query answers it (no query runs here).
        let choices = (yahui_agents::commands::AGY_CATALOG.parse)(&format!("{model}\tLuna medium\n")).unwrap();
        // The key the source looks it up by (else it would run agy's query).
        let place = r.svc.conv_place(&ConversationId::from("c_1")).unwrap();
        assert_eq!((place.1.as_deref(), place.2.as_deref()), (Some(r._dir.path()), None));
        let key: commands::CatalogKey = ("agy", None, Some(r._dir.path().to_path_buf()));
        r.svc.catalogs.lock().unwrap().insert(key, (Instant::now(), Some(Arc::new(choices))));
        let def = agents::find("agy").unwrap();
        let x = SettingSet { category: SettingCategory::Model, value: model.into() };
        let mut adm = r.admitted("");
        adm.input = r.svc.setting_input(def, &x, &ConversationId::from("c_1")).await.unwrap();
        adm.setting = Some(x);
        adm.message = false;
        // The slash menu after the paste, the picker after Enter, the box
        // after the walk's Esc (the fake shows no search text: the walk
        // waits, then leaves).
        r.set_screen(json!({
            "on_paste": agy_fixture("slash-menu.ansi"),
            "on_key": [{"key": "enter", "text": agy_fixture("setting-model-open.ansi")}, {"key": "esc", "text": agy_fixture("idle-empty.ansi")}],
        }));
        r.svc.deliver_prompt(&adm).await.unwrap();
        let result = r.svc.apply_setting(&adm).await;
        let typed = r.typed();
        let s = |k: &str, t: &str, key: &str| (k.to_owned(), t.to_owned(), key.to_owned());
        assert_eq!(typed[..3], [s("paste", "/model", ""), s("key", "", "enter"), s("text", model, "")], "{typed:?}");
        assert_eq!(typed[3..], [s("key", "", "esc")], "{typed:?}");
        // The search's bytes are the text itself, no paste brackets.
        let log = r.fb.control("fake.input_log", &json!({})).unwrap().unwrap();
        assert_eq!(log.as_array().unwrap()[2]["bytes"], model, "{log}");
        assert!(!result.confirmed && result.reason.is_some(), "{result:?}");
    }

    /// Claude Code's answer to a bare picker command, as 2.1.346 records it
    /// once the picker is closed: the caveat, the command, the output.
    fn claude_picker_answer(n: &str, ts: &str, command: &str, out: &str) -> Vec<Value> {
        let user = |id: String, c: String, meta: bool| {
            json!({"type": "user", "uuid": id, "parentUuid": null, "isMeta": meta, "sessionId": "s1", "timestamp": ts, "version": "2.1.346",
                   "cwd": "/Users/example/demo", "message": {"role": "user", "content": c}})
        };
        vec![
            user(format!("{n}-cav"), "<local-command-caveat>Caveat: the messages below were generated by the user while running local commands.</local-command-caveat>".into(), true),
            user(format!("{n}-cmd"), format!("<command-name>/{command}</command-name>\n            <command-message>{command}</command-message>\n            <command-args></command-args>"), false),
            user(format!("{n}-out"), format!("<local-command-stdout>{out}</local-command-stdout>"), false),
        ]
    }

    /// Claude Code's `/effort` (2.1.346) while `CLAUDE_CODE_EFFORT_LEVEL`
    /// fixes another level, in the observed shape: the slider opens on the
    /// variable's level, the walk moves to the target and presses `s`, the
    /// slider closes and the record holds the agent's refusal at once. The
    /// result says so with the agent's line, without the rest of the wait;
    /// the effort the record held is the observed one. An accepted `/effort`
    /// still confirms. Before: `confirmed: false` without a reason, after
    /// the whole wait.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn claude_effort_the_agent_refuses_is_said_at_once() {
        use yahui_protocol::agent::{SettingCategory, SettingNotApplied, SettingSet};
        const REFUSAL: &str = "CLAUDE_CODE_EFFORT_LEVEL=low overrides this session — clear it and medium takes over";
        for answer in [REFUSAL, "Set effort level to medium (this session only): Balanced approach with standard implementation and testing"] {
            let r = rig("idle", true).await;
            let path = r.record(&claude_picker_answer("e0", "2026-01-01T00:00:01.000Z", "effort", "Set effort level to low (this session only): Quick, straightforward implementation"));
            let mut adm = r.admitted("/effort");
            adm.setting = Some(SettingSet { category: SettingCategory::Effort, value: "medium".into() });
            adm.message = false;
            // The slider `/effort` opened; → moves it; `s` closes it.
            r.set_screen(json!({
                "text": claude_fixture("setting346-effort.ansi"),
                "on_key": [{"key": "right", "text": claude_fixture("setting346-effort-medium.ansi")}, {"key": "s", "text": claude_fixture("idle-empty.ansi")}],
            }));
            // Claude Code writes its answer as `s` closes the slider.
            let fb = r.fb.clone();
            let answered = tokio::spawn(async move {
                for _ in 0..2000 {
                    let log = fb.control("fake.input_log", &json!({})).unwrap().unwrap();
                    if log.as_array().unwrap().iter().any(|e| e["kind"] == "key" && e["key"] == "s") {
                        super::sub_agent_tests::append(&path, &claude_picker_answer("e1", "2026-01-01T00:00:02.000Z", "effort", answer));
                        return;
                    }
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
                panic!("`s` was not pressed");
            });
            let started = Instant::now();
            let result = r.svc.apply_setting(&adm).await;
            let took = started.elapsed();
            answered.await.unwrap();
            let s = |k: &str, key: &str| (k.to_owned(), String::new(), key.to_owned());
            assert_eq!(r.typed(), [s("key", "right"), s("key", "s")]);
            if answer == REFUSAL {
                assert_eq!(
                    (result.confirmed, result.observed.as_deref(), result.from.as_deref(), result.reason.clone(), result.message.as_deref()),
                    (false, Some("low"), Some("record"), Some(SettingNotApplied::AgentRefused), Some(REFUSAL))
                );
                assert!(took < Duration::from_secs(3), "{took:?}");
            } else {
                assert_eq!((result.confirmed, result.observed.as_deref(), result.reason, result.message), (true, Some("medium"), None, None));
            }
        }
    }

    /// agy's feedback survey: an ordinary message waits (`menu_open`, may
    /// be sent anyway); sent anyway, the survey's Skip (`0`) goes first,
    /// then, once the empty box is back, the message as usual. Before: the
    /// paste went into the survey, which took a leading digit as its answer.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_message_sent_anyway_skips_agys_survey_first() {
        let r = rig_for("agy", "idle", false).await;
        r.set_screen(json!({
            "text": agy_fixture("survey-native.ansi"),
            "on_key": {"key": "0", "text": agy_fixture("idle-empty.ansi")},
            "on_paste": agy_fixture("draft.ansi"),
        }));
        let cmd = r.gate("cmd_1");
        let text = "1 synthetic digit probe";
        let e = r.svc.deliver_prompt(&r.admitted(text)).await.unwrap_err();
        assert_eq!(reason(&e), Some(UnavailableReason::MenuOpen.word()));
        assert!(may_send_anyway(&e), "{e:?}");
        assert!(r.typed().is_empty());
        let mut adm = r.admitted(text);
        adm.force = true;
        r.svc.deliver_prompt(&adm).await.unwrap();
        let s = |k: &str, t: &str, key: &str| (k.to_owned(), t.to_owned(), key.to_owned());
        assert_eq!(r.typed(), [s("key", "", "0"), s("paste", text, ""), s("key", "", "enter")]);
        r.svc.finish(&r.id, &cmd, Delivered::Settled);
    }

    /// The survey's Skip gives no empty box back: refused, nothing typed
    /// after the key, and not to be sent anyway again.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_message_sent_anyway_is_refused_when_the_survey_stays() {
        let r = rig_for("agy", "idle", false).await;
        r.set_screen(json!({"text": agy_fixture("survey-native.ansi")}));
        let _cmd = r.gate("cmd_1");
        let mut adm = r.admitted("synthetic probe");
        adm.force = true;
        let e = r.svc.deliver_prompt(&adm).await.unwrap_err();
        assert_eq!(reason(&e), Some(UnavailableReason::MenuOpen.word()));
        assert!(!may_send_anyway(&e), "{e:?}");
        assert_eq!(r.typed(), [("key".to_owned(), String::new(), "0".to_owned())]);
    }

    /// agy holds a typed message only inside a turn: a read of its screen
    /// that shows held rows, while its record shows the main session's turn
    /// running, publishes working (derived) over the backend's `done`; with
    /// the turn no longer running, or nothing held, the backend's word
    /// stands again. Observed: Herdr reported `done` while agy 1.6.4 waited
    /// on a background command and its scheduled checks with two messages
    /// held. Before: the backend's `done` stood (the app showed agy idle).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn agy_holding_messages_in_a_running_turn_is_working_over_the_backends_done() {
        let r = rig_for("agy", "done", true).await;
        let reader = agents::find("agy").unwrap().screen.unwrap();
        let status = |r: &Rig| r.engine.terminal(r.id.as_str()).and_then(|t| t.status).map(|s| (s.state, s.source == StatusSource::Derived));
        let turn_runs = |r: &Rig, on: bool| {
            r.svc.inner.lock().unwrap().convs.get_mut(&ConversationId::from("c_1")).unwrap().turn_runs = on;
            r.engine.republish();
        };
        let working = Some(("working".to_owned(), true));
        let done = Some(("done".to_owned(), false));
        turn_runs(&r, true);
        assert_eq!(status(&r), done, "nothing read held yet");
        r.set_screen(json!({"text": agy_fixture("v164-tasks-more-queued.txt")}));
        r.svc.read_screen(&r.id, "main", "term-1", reader).await.unwrap();
        assert_eq!(status(&r), working);
        turn_runs(&r, false);
        assert_eq!(status(&r), done, "the record's turn no longer runs");
        turn_runs(&r, true);
        assert_eq!(status(&r), working);
        r.set_screen(json!({"text": agy_fixture("v164-tasks-more.txt")}));
        r.svc.read_screen(&r.id, "main", "term-1", reader).await.unwrap();
        assert_eq!(status(&r), done, "nothing held");
    }

    // -- `agent.verify_session` (Codex 0.175's `/status`) -----------------

    /// A Codex screen from the reader's fixtures.
    fn codex_fixture(name: &str) -> String {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../yahui-agents/tests/fixtures/screens/codex").join(name);
        std::fs::read_to_string(p).unwrap()
    }

    const ORIGINAL: &str = "00000000-0000-4000-8000-000000000001";
    const NEWER: &str = "00000000-0000-4000-8000-000000000004";

    struct PanelProcess(std::process::Child);
    impl Drop for PanelProcess {
        fn drop(&mut self) {
            // This test owns the entire newly created process group.
            unsafe { libc::kill(-(self.0.id() as i32), libc::SIGKILL); }
            let _ = self.0.wait();
        }
    }

    async fn panel_rig() -> (Rig, PanelProcess) {
        use std::os::unix::process::CommandExt;
        let r = rig_for("codex", "idle", true).await;
        let child = PanelProcess(std::process::Command::new("sh").args(["-c", "sleep 120 & wait"]).process_group(0).spawn().unwrap());
        r.fb.control("fake.set_terminal", &json!({"session":"main","terminal_id":"term-1","pid":child.0.id()})).unwrap().unwrap();
        r.engine.refresh_all().await;
        r.svc.inner.lock().unwrap().bindings.remove(&r.id);
        for _ in 0..30 {
            let t = r.engine.terminal(r.id.as_str()).unwrap();
            r.svc.probe(&t).await;
            if r.svc.inner.lock().unwrap().bindings.get(&r.id).is_some_and(|b| b.process.is_some()) { break; }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let sessions = r._dir.path().join(".codex/sessions/2026/01/01");
        std::fs::create_dir_all(&sessions).unwrap();
        for id in [ORIGINAL, NEWER] {
            std::fs::write(sessions.join(format!("rollout-2026-01-01T00-00-00-{id}.jsonl")), format!("{{\"type\":\"session_meta\",\"payload\":{{\"id\":\"{id}\",\"source\":\"cli\"}}}}\n")).unwrap();
        }
        r.set_screen(json!({"text": codex_fixture("idle-empty.ansi")}));
        (r, child)
    }

    impl Rig {
        fn panel_sequence(&self, id: &str) {
            self.set_screen(json!({"text": codex_fixture("idle-empty.ansi")}));
            self.set_screen(json!({"after": codex_fixture("v175-status-overview.ansi"), "on_key": [
                {"key":"right","text":codex_fixture("v175-status-session.ansi").replace(ORIGINAL,id)},
                {"key":"esc","text":codex_fixture("idle-empty.ansi")}
            ]}));
        }
        fn panel_params(&self, command: &str) -> CommandSubmitParams {
            let (rt, _) = self.engine.locate(IdKind::Terminal, self.id.as_str()).unwrap();
            serde_json::from_value(json!({"machine_id":"m_t","command_id":command,"kind":"agent.verify_session",
                "target":{"runtime_id":rt.runtime_id,"terminal_id":self.id},"preconditions":{"runtime_epoch":rt.epoch},"input":{}})).unwrap()
        }
    }

    /// The check binds a terminal whose process holds no record to the
    /// session its panel named (`session_panel`); checked again, to the
    /// one it names then.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn daemon_panel_binds_without_owned_rollout() {
        let (r, _child) = panel_rig().await;
        r.panel_sequence(ORIGINAL);
        let p = r.panel_params("check_1");
        let a = r.svc.admit(&p.command_id, &p, &AgentIntent::VerifySession(Default::default()), None).await.unwrap();
        let result = r.svc.verify_session(&a).await.unwrap();
        assert_eq!(result.outcome, VerifyOutcome::Verified);
        assert_eq!(result.session_id.as_deref(), Some(ORIGINAL));
        r.svc.finish(&r.id, &p.command_id, Delivered::Settled);
        assert_eq!(r.svc.inner.lock().unwrap().bindings[&r.id].reason, "session_panel");
        let mut check = r.admitted("");
        check.conversation = result.conversation_id.unwrap();
        check.token = result.binding_token.unwrap();
        check.verify = true;
        r.panel_sequence(NEWER);
        assert_eq!(r.svc.verify_session(&check).await.unwrap().session_id.as_deref(), Some(NEWER));
        let inner = r.svc.inner.lock().unwrap();
        let b = &inner.bindings[&r.id];
        assert_eq!((b.reason, inner.convs[b.conversation.as_ref().unwrap()].session_id.as_str()), ("session_panel", NEWER));
    }

    /// A panel binding outlives a restart of the source: the restarted
    /// service binds the terminal again, to the same conversation with the
    /// same token, when its probe finds the process that was checked and
    /// the session's record exists. Another process in the terminal, or a
    /// kept binding whose session has no record, drops it (from the file
    /// too). Before: the restarted source had the terminal back at
    /// `awaiting_first_prompt`.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn daemon_panel_binding_outlives_a_restart_of_the_source() {
        let (r, mut child) = panel_rig().await;
        r.panel_sequence(ORIGINAL);
        let p = r.panel_params("check_kept");
        let a = r.svc.admit(&p.command_id, &p, &AgentIntent::VerifySession(Default::default()), None).await.unwrap();
        let result = r.svc.verify_session(&a).await.unwrap();
        r.svc.finish(&r.id, &p.command_id, Delivered::Settled);
        let restart = || AgentService::new(r.engine.clone(), r.svc.cfg.clone());
        let probed = |svc: Arc<AgentService>| {
            let (engine, id) = (r.engine.clone(), r.id.clone());
            async move {
                for _ in 0..30 {
                    svc.probe(&engine.terminal(id.as_str()).unwrap()).await;
                    if svc.inner.lock().unwrap().bindings.get(&id).is_some_and(|b| b.process.is_some()) {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
                let inner = svc.inner.lock().unwrap();
                let b = &inner.bindings[&id];
                (b.reason, b.conversation.clone(), b.token.clone(), inner.unheld.len())
            }
        };
        assert_eq!(probed(restart()).await, ("session_panel", result.conversation_id.clone(), result.binding_token.clone(), 1));

        // Kept for a session without a record: dropped.
        let file = r.svc.cfg.unheld_file.clone().unwrap();
        let kept = std::fs::read_to_string(&file).unwrap();
        std::fs::write(&file, kept.replace(ORIGINAL, "00000000-0000-4000-8000-000000000009")).unwrap();
        assert_eq!(probed(restart()).await, ("awaiting_first_prompt", None, None, 0));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "[]");

        // Another process in the terminal (the checked one ended): dropped.
        use std::os::unix::process::CommandExt;
        std::fs::write(&file, kept).unwrap();
        child.0.kill().unwrap();
        child.0.wait().unwrap();
        let other = PanelProcess(std::process::Command::new("sh").args(["-c", "sleep 120 & wait"]).process_group(0).spawn().unwrap());
        r.fb.control("fake.set_terminal", &json!({"session":"main","terminal_id":"term-1","pid":other.0.id()})).unwrap().unwrap();
        r.engine.refresh_all().await;
        assert_eq!(probed(restart()).await, ("awaiting_first_prompt", None, None, 0));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn daemon_panel_two_terminals_share_files_without_sharing_bindings() {
        use std::os::unix::process::CommandExt;
        let (r, _first) = panel_rig().await;
        // An unrelated process (this test host) holds both records, as a shared daemon does.
        let sessions = r._dir.path().join(".codex/sessions/2026/01/01");
        let _held: Vec<_> = [ORIGINAL, NEWER].iter().map(|id| std::fs::OpenOptions::new().append(true)
            .open(sessions.join(format!("rollout-2026-01-01T00-00-00-{id}.jsonl"))).unwrap()).collect();
        let second = PanelProcess(std::process::Command::new("sh").args(["-c", "sleep 120 & wait"]).process_group(0).spawn().unwrap());
        r.fb.control("fake.set_terminal", &json!({"session":"main","terminal_id":"term-2","pid":second.0.id(),"agent":"codex","status":"idle"})).unwrap().unwrap();
        r.engine.reread("main").await;
        let runtime = r.engine.terminal(r.id.as_str()).unwrap().runtime_id;
        let id = r.engine.live_terminals().iter().find(|t| t.runtime_id == runtime && r.engine.locate(IdKind::Terminal, t.id.as_str()).unwrap().1 == "term-2").unwrap().id.clone();
        let other = Rig { _dir: tempfile::tempdir().unwrap(), fb: r.fb.clone(), engine: r.engine.clone(), svc: r.svc.clone(), id };
        for _ in 0..30 {
            r.svc.probe(&r.engine.terminal(other.id.as_str()).unwrap()).await;
            if r.svc.inner.lock().unwrap().bindings.get(&other.id).is_some_and(|b| b.process.is_some()) { break; }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        for (pane, id, command) in [(&r, ORIGINAL, "check_left"), (&other, NEWER, "check_right")] {
            pane.panel_sequence(id);
            let p = pane.panel_params(command);
            let a = pane.svc.admit(&p.command_id, &p, &AgentIntent::VerifySession(Default::default()), None).await.unwrap();
            let result = pane.svc.verify_session(&a).await.unwrap();
            assert_eq!(result.outcome, VerifyOutcome::Verified);
            assert_eq!(result.session_id.as_deref(), Some(id));
            pane.svc.finish(&pane.id, &p.command_id, Delivered::Settled);
        }
        let inner = r.svc.inner.lock().unwrap();
        assert_ne!(inner.bindings[&r.id].conversation, inner.bindings[&other.id].conversation);
        assert_ne!(inner.bindings[&r.id].process, inner.bindings[&other.id].process);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn daemon_panel_refuses_drafts_stale_runtime_and_replaced_process() {
        let (r, mut child) = panel_rig().await;
        let mut p = r.panel_params("check_2");
        p.preconditions.runtime_epoch = Some("old".into());
        assert!(r.svc.admit(&p.command_id, &p, &AgentIntent::VerifySession(Default::default()), None).await.is_err());
        assert!(r.typed().is_empty());
        p = r.panel_params("check_3");
        let a = r.svc.admit(&p.command_id, &p, &AgentIntent::VerifySession(Default::default()), None).await.unwrap();
        r.set_screen(json!({"text": codex_fixture("draft.ansi")}));
        assert_eq!(details_word(&r.svc.verify_session(&a).await.unwrap_err()).as_deref(), Some("draft_present"));
        assert!(r.typed().is_empty());
        r.panel_sequence(ORIGINAL);
        child.0.kill().unwrap(); child.0.wait().unwrap();
        assert!(r.svc.verify_session(&a).await.is_err());
        assert!(r.typed().is_empty());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn daemon_panel_refuses_runtime_restart_after_admission() {
        let (r, _child) = panel_rig().await;
        let p = r.panel_params("check_restart");
        let a = r.svc.admit(&p.command_id, &p, &AgentIntent::VerifySession(Default::default()), None).await.unwrap();
        r.fb.control("fake.restart", &json!({"session":"main"})).unwrap().unwrap();
        r.engine.refresh_all().await;
        r.panel_sequence(ORIGINAL);
        assert!(r.svc.verify_session(&a).await.is_err());
        assert!(r.typed().is_empty());
    }

    /// Codex bound to `c_1` (session `s1`) while its process holds another
    /// session (`session_unclear`); its screen the empty input box.
    async fn unclear_codex(status: &str) -> Rig {
        let r = rig_for("codex", status, true).await;
        r.svc.inner.lock().unwrap().bindings.get_mut(&r.id).unwrap().moved = Some(Moved::Unclear(NEWER.into()));
        r.set_screen(json!({"text": codex_fixture("idle-empty.ansi")}));
        r
    }

    impl Rig {
        /// The admitted session check, as `admit` makes it for Codex.
        fn check(&self) -> Admitted {
            let codex = agents::find("codex").unwrap();
            Admitted {
                input: AgentInput::Prompt { text: "/status".into(), submit_key: "enter" },
                reader: codex.screen,
                def: AgentRef(codex),
                message: false,
                verify: true,
                ..self.admitted("unused")
            }
        }

        /// What the conversation's capabilities say about the check.
        fn check_capability(&self, id: &str) -> (bool, Option<UnavailableReason>) {
            let t = self.engine.terminal(self.id.as_str());
            let rt = self.engine.locate(IdKind::Terminal, self.id.as_str()).map(|(rt, _)| rt);
            let inner = self.svc.inner.lock().unwrap();
            let c = inner.convs.get(&ConversationId::from(id)).unwrap();
            let moved = inner.bindings.get(&self.id).and_then(|b| b.moved.clone());
            let caps = AgentService::capabilities_of(c, t.as_ref(), rt.as_ref(), inner.gates.get(&self.id), inner.screens.get(&self.id), moved, false, false, None);
            (caps.allows(AGENT_VERIFY_SESSION), caps.unavailable.get(AGENT_VERIFY_SESSION).copied())
        }
    }

    fn typed(kind: &str, text: &str, key: &str) -> (String, String, String) {
        (kind.to_owned(), text.to_owned(), key.to_owned())
    }

    /// The whole walk: `/status` and Enter into the empty box, the panel
    /// seen, Right while it shows until the Session tab names the id, Esc
    /// while it still shows; the id read whole. The fake proves no process
    /// here, so the id matches no held session: nothing is bound.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_session_check_opens_reads_and_closes_the_panel() {
        for status in ["idle", "working"] {
            let r = unclear_codex(status).await;
            let overview = codex_fixture("v175-status-overview.ansi");
            let configuration = overview.replace("Token usage:", "Directory:  ");
            r.set_screen(json!({
                "after": overview,
                "on_key": [
                    {"key": "right", "text": configuration},
                    {"key": "right", "text": codex_fixture("v175-status-session.ansi")},
                    {"key": "esc", "text": codex_fixture("idle-empty.ansi")},
                ],
            }));
            let res = r.svc.verify_session(&r.check()).await.unwrap();
            assert_eq!(
                r.typed(),
                [typed("prompt", "/status", "enter"), typed("key", "", "right"), typed("key", "", "right"), typed("key", "", "esc")],
                "{status}"
            );
            assert_eq!((res.outcome, res.reason, res.session_id.as_deref()), (VerifyOutcome::NotVerified, Some(NotVerifiedReason::NoMatch), Some(ORIGINAL)), "{status}");
            assert!(res.conversation_id.is_none());
            let inner = r.svc.inner.lock().unwrap();
            assert_eq!(inner.bindings.get(&r.id).unwrap().conversation.as_ref().map(|c| c.as_str()), Some("c_1"));
            assert!(inner.checked.is_empty());
            // The panel was never recorded as the user's menu; the box after it is.
            assert_eq!(inner.screens.get(&r.id).map(|o| o.state.clone()), Some(ScreenState::Input { input: yahui_agents::screen::InputBox::Empty }));
        }
    }

    /// The command goes only into the empty box: a draft (Codex would send
    /// `/status …` as a message), the panel already open, a dialog or a
    /// screen it does not know refuse with nothing typed.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_session_check_types_nothing_but_into_the_empty_box() {
        for (screen, want) in [
            (codex_fixture("draft.ansi"), UnavailableReason::DraftPresent),
            (codex_fixture("v175-status-overview.ansi"), UnavailableReason::MenuOpen),
            (codex_fixture("v175-form-other.ansi"), UnavailableReason::RequestPending),
            ("something the reader does not know\n".to_owned(), UnavailableReason::ScreenUnknown),
        ] {
            let r = unclear_codex("idle").await;
            r.set_screen(json!({"text": screen}));
            let e = r.svc.verify_session(&r.check()).await.unwrap_err();
            assert_eq!(reason(&e), Some(want.word()), "{want:?}");
            assert!(r.typed().is_empty(), "{want:?}");
        }
    }

    /// The panel does not show after the command (it went in as text), or
    /// goes away after a tab key: nothing more is pressed, Esc included.
    /// A Session row whose id is cut: the panel is closed, nothing read.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_session_check_stops_where_the_panel_is_not_seen() {
        let r = unclear_codex("idle").await;
        r.set_screen(json!({"after": codex_fixture("idle-empty.ansi")}));
        let res = r.svc.verify_session(&r.check()).await.unwrap();
        assert_eq!((res.outcome, res.reason, res.session_id), (VerifyOutcome::NotVerified, Some(NotVerifiedReason::PanelNotSeen), None));
        assert_eq!(r.typed(), [typed("prompt", "/status", "enter")]);

        let r = unclear_codex("idle").await;
        r.set_screen(json!({"after": codex_fixture("v175-status-overview.ansi"), "on_key": [{"key": "right", "text": codex_fixture("idle-empty.ansi")}]}));
        let res = r.svc.verify_session(&r.check()).await.unwrap();
        assert_eq!(res.reason, Some(NotVerifiedReason::PanelNotSeen));
        assert_eq!(r.typed(), [typed("prompt", "/status", "enter"), typed("key", "", "right")]);

        let r = unclear_codex("idle").await;
        let cut = codex_fixture("v175-status-session.ansi").replace(ORIGINAL, "00000000-0000-4000-8000-0000000…");
        r.set_screen(json!({"after": cut, "on_key": [{"key": "esc", "text": codex_fixture("idle-empty.ansi")}]}));
        let res = r.svc.verify_session(&r.check()).await.unwrap();
        assert_eq!((res.reason, res.session_id), (Some(NotVerifiedReason::SessionUnreadable), None));
        // On the Session tab already: Right twice finds no id, then Esc.
        assert_eq!(r.typed().last(), Some(&typed("key", "", "esc")));
        assert_eq!(r.typed().iter().filter(|t| t.2 == "right").count(), 2);
    }

    /// Bound to the session the panel named: the conversation and token
    /// change, the session is clear (sending on), and the check is listed
    /// only while it is not. A menu read in the terminal afterwards ends
    /// the check: the session is unclear.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_checked_session_is_bound_until_a_menu_shows() {
        let r = unclear_codex("idle").await;
        Rig::screen_rpc(r.svc.clone(), r.id.clone()).await;
        assert_eq!(r.check_capability("c_1"), (true, None));
        let codex = agents::find("codex").unwrap();
        let process = ProcessKey { pid: 4242, start: "Mon Dec 7 09:35:50 2026".into() };
        let held: std::collections::BTreeSet<String> = ["s1".to_owned(), ORIGINAL.to_owned()].into();
        let (conv, token) = r.svc.bind_checked(&r.id, codex, &process, ORIGINAL, None, held.clone(), None).unwrap();
        assert_ne!(conv.as_str(), "c_1");
        assert_ne!(token.as_str(), "b_1");
        {
            let inner = r.svc.inner.lock().unwrap();
            let b = inner.bindings.get(&r.id).unwrap();
            assert_eq!((b.conversation.as_ref(), b.token.as_ref(), &b.moved), (Some(&conv), Some(&token), &None));
            assert_eq!(inner.convs.get(&conv).map(|c| c.session_id.as_str()), Some(ORIGINAL));
            assert!(inner.convs.get(&ConversationId::from("c_1")).is_some_and(|c| c.terminal.is_none() && c.binding.is_none()));
        }
        // Clear now: no check offered, sending on.
        assert_eq!(r.check_capability(conv.as_str()), (false, None));
        // Another process: nothing bound.
        let other = ProcessKey { pid: 1, start: "x".into() };
        assert!(r.svc.bind_checked(&r.id, codex, &other, "s1", None, held, None).is_none());
        // The resume picker read in the terminal: the check no longer stands.
        r.set_screen(json!({"text": codex_fixture("v175-status-overview.ansi")}));
        Rig::screen_rpc(r.svc.clone(), r.id.clone()).await;
        let inner = r.svc.inner.lock().unwrap();
        assert!(inner.checked.get(&r.id).is_some_and(|c| !c.stands(Instant::now())));
        assert!(matches!(inner.bindings.get(&r.id).unwrap().moved, Some(Moved::Unclear(_))));
    }

    // -- A session switch in the terminal, against the process's own files --

    /// Codex's process in the terminal, as a real process (this test owns
    /// its process group): it holds the rollout of `first` open for
    /// writing, as Codex holds the session it started with, and that of
    /// `then` too once `go` exists (a `/resume` of an earlier session in the
    /// terminal: Codex keeps its launch session held). Bound to `first`.
    async fn holding_rig(first: &str, then: &str) -> (Rig, PanelProcess, PathBuf) {
        use std::os::unix::process::CommandExt;
        let r = rig_for("codex", "idle", true).await;
        let sessions = r._dir.path().join(".codex/sessions/2026/01/01");
        std::fs::create_dir_all(&sessions).unwrap();
        let file = |id: &str| sessions.join(format!("rollout-2026-01-01T00-00-00-{id}.jsonl"));
        for id in [first, then] {
            std::fs::write(file(id), format!("{{\"type\":\"session_meta\",\"payload\":{{\"id\":\"{id}\",\"source\":\"cli\"}}}}\n")).unwrap();
        }
        let go = r._dir.path().join("go");
        let script = r#"exec 3>>"$1"; while [ ! -e "$3" ]; do sleep 0.02; done; exec 4>>"$2"; sleep 120 & wait"#;
        let child = PanelProcess(
            std::process::Command::new("sh").args(["-c", script, "sh"]).arg(file(first)).arg(file(then)).arg(&go).process_group(0).spawn().unwrap(),
        );
        r.fb.control("fake.set_terminal", &json!({"session":"main","terminal_id":"term-1","pid":child.0.id()})).unwrap().unwrap();
        r.engine.refresh_all().await;
        r.svc.inner.lock().unwrap().bindings.remove(&r.id);
        for _ in 0..100 {
            r.svc.probe(&r.engine.terminal(r.id.as_str()).unwrap()).await;
            if r.svc.inner.lock().unwrap().bindings.get(&r.id).is_some_and(|b| b.token.is_some()) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        {
            let inner = r.svc.inner.lock().unwrap();
            let b = &inner.bindings[&r.id];
            assert_eq!(b.conversation.as_ref().map(|c| inner.convs[c].session_id.as_str()), Some(first));
            assert!(b.moved.is_none());
        }
        r.set_screen(json!({"text": codex_fixture("idle-empty.ansi")}));
        (r, child, go)
    }

    impl Rig {
        /// The process holds the second session too (`holding_rig`).
        async fn resume(&self, go: &std::path::Path) {
            let pid = self.svc.inner.lock().unwrap().bindings[&self.id].process.as_ref().unwrap().pid;
            let before = yahui_agents::binding::open_files(pid).len();
            std::fs::write(go, "").unwrap();
            for _ in 0..200 {
                if yahui_agents::binding::open_files(pid).len() > before {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            panic!("the process did not open the second rollout");
        }

        /// A message from the chat, admitted or refused (nothing is typed by
        /// the admission); the gate let go when admitted.
        async fn send(&self, command: &str) -> Result<(), ApiError> {
            let (rt, _) = self.engine.locate(IdKind::Terminal, self.id.as_str()).unwrap();
            let (conv, token) = {
                let inner = self.svc.inner.lock().unwrap();
                let b = &inner.bindings[&self.id];
                (b.conversation.clone().unwrap(), b.token.clone().unwrap())
            };
            let p: CommandSubmitParams = serde_json::from_value(json!({"machine_id":"m_t","command_id":command,"kind":"prompt.submit",
                "target":{"runtime_id":rt.runtime_id,"terminal_id":self.id},
                "preconditions":{"runtime_epoch":rt.epoch,"conversation_id":conv,"binding_token":token},
                "input":{"text":"Which port does the server use?"}})).unwrap();
            let intent = AgentIntent::Prompt(PromptSubmit { text: "Which port does the server use?".into(), attachments: Vec::new(), delivery: None, force: false });
            self.svc.admit(&p.command_id, &p, &intent, None).await?;
            self.svc.finish(&self.id, &p.command_id, Delivered::Settled);
            Ok(())
        }
    }

    /// Bound to the session Codex started with; its process now holds an
    /// earlier one too (`/resume` in the terminal), and nothing is marked
    /// moved yet (the binder has not looked again: the chat may still
    /// offer Send). The send is refused `session_unclear` by the
    /// admission's own proof, with nothing typed.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_send_after_a_resume_in_the_terminal_is_refused_before_anything_is_typed() {
        let (r, _child, go) = holding_rig(NEWER, ORIGINAL).await;
        r.send("send_before").await.unwrap();
        r.resume(&go).await;
        assert!(r.svc.inner.lock().unwrap().bindings[&r.id].moved.is_none(), "nothing marked moved");
        let e = r.send("send_after").await.unwrap_err();
        assert_eq!(reason(&e), Some(UnavailableReason::SessionUnclear.word()));
        assert!(r.typed().is_empty());
    }

    /// The resumed session checked (the process holds both), as the
    /// session check binds it: the checked conversation.
    fn check_resumed(r: &Rig) -> ConversationId {
        let codex = agents::find("codex").unwrap();
        let process = r.svc.inner.lock().unwrap().bindings[&r.id].process.clone().unwrap();
        let held: std::collections::BTreeSet<String> = [ORIGINAL.to_owned(), NEWER.to_owned()].into();
        r.svc.bind_checked(&r.id, codex, &process, ORIGINAL, None, held, None).unwrap().0
    }

    /// A check of the resumed session is evidence only while the screen
    /// reads come without a gap. Background reads that keep coming keep it
    /// (the send is admitted). Reads stopped for longer than the limit (no
    /// background tick ran: the source stalled, and a picker could have
    /// switched sessions unseen), the process holding the same two: the
    /// send is refused `session_unclear` with nothing typed, and the next
    /// read has the chat say so, with the check offered again. Before, the
    /// check stood until a picker was read, and the send went in.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_check_no_longer_stands_once_the_screen_reads_stop() {
        assert!(verify::CHECK_READ_GAP < Duration::from_secs(6));
        let (r, _child, go) = holding_rig(NEWER, ORIGINAL).await;
        r.resume(&go).await;
        let conv = check_resumed(&r);
        // A tick every 1.5 s, longer than the limit in all: it stands.
        for _ in 0..4 {
            tokio::time::sleep(Duration::from_millis(1500)).await;
            r.svc.screen_tick().await;
        }
        r.send("send_read").await.unwrap();
        // No tick for 6 s.
        tokio::time::sleep(Duration::from_secs(6)).await;
        let e = r.send("send_unread").await.unwrap_err();
        assert_eq!(reason(&e), Some(UnavailableReason::SessionUnclear.word()));
        assert!(r.typed().is_empty());
        r.svc.screen_tick().await;
        assert!(matches!(r.svc.inner.lock().unwrap().bindings[&r.id].moved, Some(Moved::Unclear(_))));
        assert_eq!(r.check_capability(conv.as_str()), (true, None));
    }

    /// No client watches the checked conversation (the user looks at
    /// another pane): the background ticks still read its terminal, so the
    /// check stands for longer than the read gap and a send is admitted. A
    /// picker shown meanwhile ends it: the send is refused
    /// `session_unclear` with nothing typed. Before, nothing read a
    /// terminal nobody watched, and the check lapsed after the gap.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_check_stands_while_nobody_watches_until_a_picker_shows() {
        let (r, _child, go) = holding_rig(NEWER, ORIGINAL).await;
        r.resume(&go).await;
        let conv = check_resumed(&r);
        assert!(r.svc.inner.lock().unwrap().convs[&conv].reader.is_none(), "nobody watches");
        let until = Instant::now() + verify::CHECK_READ_GAP + Duration::from_secs(2);
        while Instant::now() < until {
            r.svc.screen_tick().await;
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        r.send("send_unwatched").await.unwrap();
        assert!(r.svc.inner.lock().unwrap().bindings[&r.id].moved.is_none());
        // The resume picker shown in the terminal, read by the next tick.
        r.set_screen(json!({"text": codex_fixture("v175-status-overview.ansi")}));
        tokio::time::sleep(screen::INPUT_EVERY).await;
        r.svc.screen_tick().await;
        assert!(matches!(r.svc.inner.lock().unwrap().bindings[&r.id].moved, Some(Moved::Unclear(_))));
        let e = r.send("send_after_picker").await.unwrap_err();
        assert_eq!(reason(&e), Some(UnavailableReason::SessionUnclear.word()));
        assert!(r.typed().is_empty());
    }

    /// The check's capability: only for an agent with a session check,
    /// only while the session is not clear, and off for what would take
    /// the command (a draft, a dialog, a menu) or the gate.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_session_check_is_offered_while_the_session_is_unclear() {
        let r = unclear_codex("idle").await;
        Rig::screen_rpc(r.svc.clone(), r.id.clone()).await;
        assert_eq!(r.check_capability("c_1"), (true, None));
        r.set_screen(json!({"text": codex_fixture("draft.ansi")}));
        Rig::screen_rpc(r.svc.clone(), r.id.clone()).await;
        assert_eq!(r.check_capability("c_1"), (false, Some(UnavailableReason::DraftPresent)));
        r.set_screen(json!({"text": codex_fixture("idle-empty.ansi")}));
        Rig::screen_rpc(r.svc.clone(), r.id.clone()).await;
        let _cmd = r.gate("cmd_1");
        assert_eq!(r.check_capability("c_1"), (false, Some(UnavailableReason::InputBusy)));
        // Clear: not listed.
        let r = rig_for("codex", "idle", true).await;
        assert_eq!(r.check_capability("c_1"), (false, None));
        // An agent without a session check: not listed even when unclear.
        let r = rig("idle", true).await;
        r.svc.inner.lock().unwrap().bindings.get_mut(&r.id).unwrap().moved = Some(Moved::Unclear(NEWER.into()));
        assert_eq!(r.check_capability("c_1"), (false, None));
    }

    // -- Codex's trust prompts and hooks views (`request.answer`) ---------

    use super::screen::codex_hooks as hooks;

    /// Codex bound to `c_1`, waiting in `screen` (`blocked`).
    async fn codex_waits_in(screen: &str) -> Rig {
        let r = rig_for("codex", "blocked", true).await;
        r.set_screen(json!({"text": screen}));
        r
    }

    /// The id of the request a bound Codex's screen `text` is.
    fn codex_request(text: &str) -> RequestId {
        let s = if text.contains('\x1b') { yahui_agents::screen::Screen::from_ansi(text) } else { yahui_agents::screen::Screen::from_text(text) };
        let ScreenState::Dialog { dialog } = yahui_agents::screen::codex::read(&s) else { panic!("not a dialog") };
        screen::request_id("b_1", &dialog)
    }

    impl Rig {
        /// The request the screen shows now (read through `agent.screen`).
        async fn shown_request(&self) -> RequestId {
            let p = serde_json::from_value(json!({"machine_id": "m_t", "terminal_id": self.id.as_str()})).unwrap();
            self.svc.screen(p).await.unwrap().request_id.expect("a dialog")
        }

        /// `request.answer` with `option` for `request`, admitted.
        fn answering(&self, request: RequestId, option: &str) -> Admitted {
            let mut adm = self.admitted("");
            adm.message = false;
            adm.answer = Some(RequestAnswer { request_id: request, option_id: OptionId::from(option), text: None, answers: Vec::new() });
            adm
        }

        /// `request.answer` with `option` for `request`.
        async fn answer_with(&self, request: RequestId, option: &str) -> Result<AnswerResult, ApiError> {
            self.svc.answer(&self.answering(request, option)).await
        }

        /// The keys pressed in the terminal.
        fn pressed(&self) -> Vec<String> {
            self.typed().into_iter().map(|(_, _, k)| k).collect()
        }
    }

    /// Codex's hook prompt in a session: its two options answered here
    /// by the arrows and Enter; "Review hooks", chosen in the terminal, and
    /// an option that leaves the session (the folder trust's Back and
    /// `⌃c quit`) are refused with nothing pressed. Before: "Review hooks"
    /// answered by Enter.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_hook_prompt_is_answered_here_but_review_is_the_terminals() {
        let outcome = |r: Result<AnswerResult, ApiError>| r.map(|a| (a.outcome, a.confirmed)).map_err(|e| reason(&e));
        let ok = || Ok((AnswerOutcome::Sent, Some(true)));
        let refused = |r: &str| Err(Some(r.to_owned()));
        let trust = hooks::fixture("v177-folder-trust.ansi");
        // (screen, option, the outcome, the keys pressed)
        let cases = [
            (hooks::prompt(0), "o2", ok(), vec!["down", "enter"]),
            (hooks::prompt(0), "o3", ok(), vec!["down", "down", "enter"]),
            (hooks::prompt(0), "o1", refused("answer_in_terminal"), vec![]),
            (trust.clone(), "o2", refused("option_gone"), vec![]),
            (trust.clone(), "ctrl+c", refused("option_gone"), vec![]),
        ];
        let mut wrong = Vec::new();
        for (i, (screen, option, want, keys)) in cases.into_iter().enumerate() {
            let r = codex_waits_in(&screen).await;
            let request = r.shown_request().await;
            let got = (outcome(r.answer_with(request, option).await), r.pressed());
            if got != (want.clone(), keys.iter().map(|k| k.to_string()).collect()) {
                wrong.push(format!("case {i} ({option}): {got:?}, not {want:?} with {keys:?}"));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// The key that answers is pressed only on the request as offered: the
    /// screen is read again right before it, and it goes only when that
    /// read shows the same request with the cursor where the keys assume
    /// it. Here the screen changes after the read that checked the request
    /// (reads are slow: the change lands while one returns): the hook
    /// prompt with another dialog shown (the folder trust); the same prompt
    /// with its cursor on another option. Nothing is pressed. Before: Enter
    /// went to the screen as it was by then.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_key_that_answers_is_pressed_only_on_the_request_as_offered() {
        let trust = hooks::fixture("v177-folder-trust.ansi");
        let changed = |to: &str| (Some("request_changed".to_owned()), Some(codex_request(to).as_str().to_owned()));
        // (offered, option, the screen by the key, ms after the answer
        // began, the refusal and the request it names)
        let cases = [
            (hooks::prompt(1), "o2", trust.clone(), 800, changed(&trust)),
            (hooks::prompt(1), "o2", hooks::prompt(2), 800, (Some("selection_not_confirmed".to_owned()), None)),
        ];
        let mut wrong = Vec::new();
        for (i, (offered, option, then, after, want)) in cases.into_iter().enumerate() {
            let r = codex_waits_in(&offered).await;
            r.fb.control("fake.screen_delay", &json!({"session": "main", "terminal_id": "term-1", "ms": 400})).unwrap().unwrap();
            let (svc, adm) = (r.svc.clone(), r.answering(codex_request(&offered), option));
            let answer = tokio::spawn(async move { svc.answer(&adm).await });
            tokio::time::sleep(Duration::from_millis(after)).await;
            r.set_screen(json!({"text": then}));
            let got = answer.await.unwrap().map(|a| a.outcome).map_err(|e| (reason(&e), e.details.and_then(|d| d.get("current_request_id").and_then(|v| v.as_str().map(str::to_owned)))));
            if (&got, r.pressed().is_empty()) != (&Err(want.clone()), true) {
                wrong.push(format!("case {i} ({option}): {got:?} with {:?} pressed, not {want:?}", r.pressed()));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// A Codex record whose running turn has one `request_user_input_async`
    /// call asking `questions` (its JSON), unanswered, as the conversation's.
    fn queued_record(r: &Rig, questions: &str) {
        let ts = "2026-01-01T00:00:00Z";
        let sid = "0199a0a0-0000-7000-8000-000000000009";
        let rec = |t: &str, p: Value| json!({"timestamp": ts, "type": t, "payload": p}).to_string();
        let lines = [
            rec("session_meta", json!({"id": sid, "source": "cli", "cwd": "/w", "cli_version": "0.172.0", "originator": "codex_cli_rs", "timestamp": ts})),
            rec("event_msg", json!({"type": "task_started", "turn_id": "t1"})),
            rec("event_msg", json!({"type": "item_completed", "turn_id": "t1", "item": {"type": "UserMessage", "id": "u1", "content": [{"type": "text", "text": "ask me"}]}})),
            rec("response_item", json!({"type": "function_call", "name": "request_user_input_async", "arguments": json!({"questions": serde_json::from_str::<Value>(questions).unwrap()}).to_string(), "call_id": "call_9"})),
            rec("response_item", json!({"type": "function_call_output", "call_id": "call_9", "output": "{\"accepted\":true}"})),
        ];
        let path = r._dir.path().join(format!("rollout-2026-01-01T00-00-00-{sid}.jsonl"));
        std::fs::write(&path, lines.join("\n") + "\n").unwrap();
        r.svc.inner.lock().unwrap().convs.get_mut(&ConversationId::from("c_1")).unwrap().path = Some(path);
    }

    /// The answer to `q`: its option `choice`, or `text`.
    fn answer_item(q: &Question, choice: Option<usize>, text: Option<&str>) -> yahui_protocol::agent::AnswerItem {
        yahui_protocol::agent::AnswerItem { question_id: q.id.clone(), option_ids: choice.map(|i| q.options[i].id.clone()).into_iter().collect(), text: text.map(str::to_owned) }
    }

    impl Rig {
        /// `request.answer` with the submit option and one answer per question.
        fn answering_all(&self, request: RequestId, answers: Vec<yahui_protocol::agent::AnswerItem>) -> Admitted {
            let mut adm = self.answering(request, "submit");
            adm.answer.as_mut().unwrap().answers = answers;
            adm
        }

        /// What went into the terminal: each key, and each paste as `paste:<text>`.
        fn inputs(&self) -> Vec<String> {
            self.typed().into_iter().map(|(kind, text, key)| if kind == "paste" { format!("paste:{text}") } else { key }).collect()
        }

        /// The one request the live state holds after a screen read.
        async fn the_request(&self) -> Request {
            Rig::screen_rpc(self.svc.clone(), self.id.clone()).await;
            let (live, _) = self.poll();
            let [req] = live.requests.as_slice() else { panic!("one request: {live:?}") };
            req.clone()
        }
    }

    /// While the source presses an answer's keys, the screen shows the
    /// question opened, the selection moved, the dialog gone; its own reads
    /// and the background reads see that, and none of them is recorded.
    /// Every live state from the answer's start to its result carries only
    /// the request answered, until the read made once the answer has ended
    /// shows the dialog gone: the request leaves then and does not come
    /// back. Codex's queued question (hand-written screens: collapsed above
    /// the input box, opened by ⇧←) answered from its card (the submit
    /// option, an option for its one question): the key that opens it, the
    /// arrow, Enter. Before: the opened question was published as another
    /// request while the keys went.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_answers_own_keys_publish_no_other_request() {
        let r = rig_for("codex", "blocked", true).await;
        queued_record(&r, r#"[{"title": "Which color?", "options": ["Red", "Green"]}]"#);
        let foot = "\n  GPT-6-Luna low · ~/w\n  ← for agents · ? for shortcuts\n";
        let idle = format!("› Ask Codex to do anything\n{foot}");
        let collapsed = format!("• Working (12s • esc to interrupt)\n\n• Queued follow-up inputs\n  ? 1 question\n    ⇧← to answer\n\n\n{idle}");
        let opened = "• Working (13s • esc to interrupt)\n\n• Queued follow-up inputs\n\n\n  Which color?\n\n  › 1. Red\n    2. Green\n    3. Other\n\n  enter submit   ⌃] skip   ⇧→ main prompt";
        r.set_screen(json!({"text": collapsed, "after": idle, "on_key": {"key": "shift+left", "text": opened}}));
        let (_w, _q) = r.watch().await;
        let req = r.the_request().await;
        assert_eq!((req.unavailable, req.options.iter().map(|o| o.id.as_str()).collect::<Vec<_>>()), (None, vec!["submit"]), "{req:?}");
        let [q] = req.questions.as_slice() else { panic!("one question: {req:?}") };
        assert_eq!(q.options.iter().map(|o| o.label.as_str()).collect::<Vec<_>>(), ["Red", "Green"]);

        let (svc, adm) = (r.svc.clone(), r.answering_all(req.id.clone(), vec![answer_item(q, Some(1), None)]));
        let answer = tokio::spawn(async move { svc.answer(&adm).await });
        let mut seen: Vec<Vec<RequestId>> = Vec::new();
        while !answer.is_finished() {
            r.svc.screen_tick().await;
            seen.push(r.poll().0.requests.iter().map(|q| q.id.clone()).collect());
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let out = answer.await.unwrap().unwrap();
        assert_eq!((out.outcome, out.confirmed), (AnswerOutcome::Sent, Some(true)));
        assert_eq!(r.pressed(), ["shift+left", "down", "enter"]);
        let left = seen.iter().position(|ids| ids.is_empty()).unwrap_or(seen.len());
        assert!(left > 0 && seen[..left].iter().all(|ids| *ids == [req.id.clone()]) && seen[left..].iter().all(|ids| ids.is_empty()), "{seen:?}");
        assert!(r.poll().0.requests.is_empty());
    }

    /// Codex's four queued questions (0.177.3 screens; the record's titles
    /// as they show) answered from one card with the submit option: the
    /// panel's key, then page by page the option or the pasted text, one
    /// Enter each; the last Enter closes the editor. Pages of that order not
    /// observed are CONSTRUCTED from observed ones by an edit (as in
    /// `yahui-agents/tests/codex_v177_queue.rs`). Then the same answer where
    /// the third page is not the record's third question: the two answers
    /// Codex took stand, nothing is pressed after them, and the result is
    /// `partly_answered` (`target_stale`). Before: the card was answered in
    /// the terminal (`multiple_questions`).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn codexs_queued_questions_are_answered_page_by_page_from_one_card() {
        let page = |name: &str| codex_fixture(&format!("v177-async4-{name}.txt"));
        // 1 of 2 on the question without options, empty and typed (CONSTRUCTED).
        let name = page("3of4-text").replace("  3 of 4", "  1 of 2");
        let typed = page("text-typed").replace("  2 of 3", "  1 of 2");
        // Size alone (CONSTRUCTED from Shape alone).
        let size = page("last-left").replace("Shape — Which shape should it have?", "Size — Which size should it be?").replace("Circle", "Small").replace("Square", "Large");
        let titles = [
            "Colour — Which colour should the test card use?",
            "Shape — Which shape should it have?",
            "Name — What short name should the test card have?",
            "Size — Which size should it be?",
        ];
        let questions = json!([
            {"title": titles[0], "options": ["Red", "Blue"]},
            {"title": titles[1], "options": ["Circle", "Square"]},
            {"title": titles[2]},
            {"title": titles[3], "options": ["Small", "Large"]},
        ]);
        for partial in [false, true] {
            let r = rig_for("codex", "blocked", true).await;
            queued_record(&r, &questions.to_string());
            let mut on_key = vec![json!({"key": "shift+left", "text": page("1of4")}), json!({"key": "enter", "text": page("after-first")})];
            if partial {
                on_key.push(json!({"key": "enter", "text": page("4of4")}));
            } else {
                on_key.extend([json!({"key": "enter", "text": name}), json!({"key": "enter", "text": size})]);
            }
            r.set_screen(json!({"text": page("queued"), "after": page("done"), "on_key": on_key, "on_paste": typed}));
            let (_w, _q) = r.watch().await;
            let req = r.the_request().await;
            assert_eq!((req.unavailable, req.answer_by.clone(), req.types_text), (None, Some(AnswerBy::Questions), Some(true)), "{req:?}");
            assert_eq!(req.options.iter().map(|o| o.id.as_str()).collect::<Vec<_>>(), ["submit"]);
            assert_eq!(req.questions.iter().map(|q| q.text.as_str()).collect::<Vec<_>>(), titles);
            let q = &req.questions;
            let answers = vec![answer_item(&q[0], Some(0), None), answer_item(&q[1], Some(1), None), answer_item(&q[2], None, Some("violet test")), answer_item(&q[3], Some(1), None)];
            let got = r.svc.answer(&r.answering_all(req.id.clone(), answers)).await;
            if partial {
                let e = got.expect_err("partly answered");
                assert_eq!((reason(&e).as_deref(), e.code.clone()), (Some("partly_answered"), ApiErrorCode::TargetStale), "{e:?}");
                assert_eq!(r.inputs(), ["shift+left", "enter", "down", "enter"]);
            } else {
                let out = got.unwrap();
                assert_eq!((out.outcome, out.confirmed), (AnswerOutcome::Sent, Some(true)));
                assert_eq!(r.inputs(), ["shift+left", "enter", "down", "enter", "paste:violet test", "enter", "down", "enter"]);
            }
        }
    }

    /// Codex 0.177.3 asks one queued question and its turn ends a moment
    /// later (observed in a test session: the panel `v177-async1-queued.txt`
    /// while the turn runs, `v177-async1-ended.txt` once it ended; the
    /// record's lines as Codex wrote them, the texts made up). Codex drops
    /// the question with its turn (the panel goes, its key opens nothing),
    /// so the card stays the same question form: the same request id and
    /// question ids, the submit option, a typed answer; the record read
    /// before the screen (seen live) gives it at once. Its answer is one
    /// message, an answer as Codex gives it to the model, sent as a prompt
    /// is: refused with nothing typed while the panel is still drawn (the
    /// screen does not match the record) or the box holds a draft; the text
    /// and Enter into the empty box (a styled read of it: 0.174's), confirmed
    /// when the record shows the message, and the card leaves as the next
    /// turn begins. A lone question without options: answered in the
    /// terminal while the turn runs, by its text once it ended. Before:
    /// read-only (`turn_ended`), an answer refused `request_gone`.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn codexs_queued_question_is_answered_by_a_message_once_its_turn_ended() {
        // (the question, its answer: an option or text, the answer Codex is given)
        let cases = [
            (json!({"title": "Fruit — Pick a fruit", "options": ["Apple", "Pear"]}), Some(1), None, "Pear"),
            (json!({"title": "Name — Type a name"}), None, Some("Plain"), "Plain"),
        ];
        for (question, choice, text, given) in cases {
            let r = rig_for("codex", "blocked", true).await;
            let sid = "0199a0a0-0000-7000-8000-00000000000a";
            let rec = |t: &str, p: Value| json!({"timestamp": "2026-01-01T00:00:00Z", "type": t, "payload": p});
            let asks = json!({"questions": [question.clone()]});
            let path = r._dir.path().join(format!("rollout-2026-01-01T00-00-00-{sid}.jsonl"));
            r.svc.inner.lock().unwrap().convs.get_mut(&ConversationId::from("c_1")).unwrap().path = Some(path.clone());
            super::sub_agent_tests::append(&path, &[
                rec("session_meta", json!({"id": sid, "source": "cli", "cwd": "/w", "cli_version": "0.177.3", "originator": "codex_cli_rs", "timestamp": "2026-01-01T00:00:00Z"})),
                rec("event_msg", json!({"type": "task_started", "turn_id": "t1"})),
                rec("event_msg", json!({"type": "item_completed", "turn_id": "t1", "item": {"type": "UserMessage", "id": "u1", "content": [{"type": "text", "text": "give me a questionnaire"}]}})),
                rec("response_item", json!({"type": "function_call", "name": "request_user_input_async", "arguments": asks.to_string(), "call_id": "call_f"})),
                rec("event_msg", json!({"type": "item_completed", "turn_id": "t1", "item": {"type": "AgentMessage", "id": "call_f", "content": [{"type": "Text", "text": "the question"}], "phase": "final_answer", "delivery": "async", "questions": asks["questions"]}})),
                rec("response_item", json!({"type": "function_call_output", "call_id": "call_f", "output": "{\"accepted\":true}"})),
            ]);
            r.set_screen(json!({"text": codex_fixture("v177-async1-queued.txt")}));
            let (_w, _q) = r.watch().await;
            let asked = r.the_request().await;
            if choice.is_some() {
                assert_eq!((asked.unavailable, asked.answer_by.clone()), (None, Some(AnswerBy::Questions)), "{asked:?}");
            } else {
                assert_eq!((asked.unavailable, asked.unavailable_detail.as_deref()), (Some(UnavailableReason::AnswerInTerminal), Some("no_options")), "{asked:?}");
            }
            let rows = |q: &Request| q.questions.iter().map(|q| (q.id.clone(), q.text.clone(), q.options.clone())).collect::<Vec<_>>();
            // Codex still holds it: no `lapsed`, no `dismiss`; a dismiss is
            // refused as an option the request does not have, nothing pressed.
            assert_eq!((asked.lapsed.clone(), asked.option("dismiss")), (None, None), "{asked:?}");
            if choice.is_some() {
                let e = r.answer_with(asked.id.clone(), "dismiss").await.expect_err("no such option");
                assert_eq!(reason(&e).as_deref(), Some("option_gone"), "{e:?}");
                assert!(r.typed().is_empty(), "{:?}", r.typed());
            }

            // The turn ends: its last lines, then the idle screen and the status.
            super::sub_agent_tests::append(
                &path,
                &[
                    rec("event_msg", json!({"type": "item_completed", "turn_id": "t1", "item": {"type": "AgentMessage", "id": "m1", "content": [{"type": "Text", "text": "Question sent."}], "phase": "final_answer"}})),
                    rec("response_item", json!({"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": "Question sent."}], "phase": "final_answer"})),
                    rec("event_msg", json!({"type": "task_complete", "turn_id": "t1", "last_agent_message": "Question sent."})),
                ],
            );
            let check = |lapsed: &Request| {
                assert_eq!((&lapsed.id, rows(lapsed), &lapsed.tool_call), (&asked.id, rows(&asked), &asked.tool_call), "{lapsed:?}");
                assert_eq!(
                    (lapsed.unavailable, lapsed.answer_by.clone(), lapsed.types_text, lapsed.options.iter().map(|o| o.id.as_str()).collect::<Vec<_>>()),
                    (None, Some(AnswerBy::Questions), Some(true), vec!["submit", "dismiss"])
                );
                assert_eq!((lapsed.lapsed.clone(), lapsed.option("dismiss").map(|o| o.kind.clone())), (Some(LapseReason::TurnEnded), Some(OptionKind::Dismiss)));
                assert!(lapsed.questions.iter().all(|q| q.allows_text == Some(true)), "{lapsed:?}");
            };
            // The record read first (seen live): the panel's last read still
            // stands, and its request is already the one after the turn.
            let (live, _) = r.poll();
            let [held] = live.requests.as_slice() else { panic!("one request: {live:?}") };
            check(held);
            let q = held.questions[0].clone();
            let answer = || r.answering_all(asked.id.clone(), vec![answer_item(&q, choice, text)]);
            // The panel still drawn: refused, nothing typed.
            let e = r.svc.answer(&answer()).await.expect_err("the screen does not match the record");
            assert_eq!(reason(&e).as_deref(), Some("answer_in_terminal"), "{e:?}");
            assert!(r.typed().is_empty(), "{:?}", r.typed());
            r.set_screen(json!({"text": codex_fixture("v177-async1-ended.txt")}));
            r.fb.control("fake.set_terminal", &json!({"session": "main", "terminal_id": "term-1", "status": "done"})).unwrap().unwrap();
            r.engine.reread("main").await;
            check(&r.the_request().await);
            assert!(r.poll().1.allows(REQUEST_ANSWER));
            // A draft in the box: refused as a prompt is, nothing typed, the card stays.
            r.set_screen(json!({"text": codex_fixture("v174-draft-120.ansi")}));
            let e = r.svc.answer(&answer()).await.expect_err("a draft");
            assert_eq!(reason(&e).as_deref(), Some("draft_present"), "{e:?}");
            assert!(r.typed().is_empty(), "{:?}", r.typed());
            check(&r.the_request().await);

            // The empty box: the message and Enter; the record shows it as the next turn's.
            r.set_screen(json!({"text": codex_fixture("v174-idle-120.ansi")}));
            let title = question["title"].as_str().unwrap();
            let message = format!("<send_user_message_question_reply>\n[{{\"answer\":\"{given}\",\"question\":\"{title}\",\"questionItemId\":\"[\\\"request_user_input_async\\\",\\\"call_f\\\",0]\"}}]\n</send_user_message_question_reply>");
            let (svc, adm) = (r.svc.clone(), answer());
            let task = tokio::spawn(async move { svc.answer(&adm).await });
            let mut written = false;
            while !task.is_finished() {
                tokio::time::sleep(Duration::from_millis(50)).await;
                if !written && !r.typed().is_empty() {
                    super::sub_agent_tests::append(
                        &path,
                        &[
                            rec("event_msg", json!({"type": "task_started", "turn_id": "t2"})),
                            rec("event_msg", json!({"type": "item_completed", "turn_id": "t2", "item": {"type": "UserMessage", "id": "u2", "content": [{"type": "text", "text": message.clone()}]}})),
                        ],
                    );
                    written = true;
                }
                r.poll();
            }
            let out = task.await.unwrap().unwrap();
            assert_eq!((out.outcome, out.reason, out.confirmed), (AnswerOutcome::Sent, None, Some(true)));
            assert_eq!(r.typed(), [("prompt".to_owned(), message.clone(), "enter".to_owned())]);
            Rig::screen_rpc(r.svc.clone(), r.id.clone()).await;
            assert!(r.poll().0.requests.is_empty(), "{:?}", r.poll().0.requests);
        }
    }

    /// The record of [`queued_record`] whose turn ended (the questions
    /// unanswered), the screen idle and the status `done`: Codex dropped
    /// them. The record's path.
    async fn lapsed_record(r: &Rig, questions: &str) -> std::path::PathBuf {
        queued_record(r, questions);
        let path = r._dir.path().join("rollout-2026-01-01T00-00-00-0199a0a0-0000-7000-8000-000000000009.jsonl");
        super::sub_agent_tests::append(&path, &[json!({"timestamp": "2026-01-01T00:00:05Z", "type": "event_msg", "payload": {"type": "task_complete", "turn_id": "t1"}})]);
        r.set_screen(json!({"text": codex_fixture("v177-async1-ended.txt")}));
        r.fb.control("fake.set_terminal", &json!({"session": "main", "terminal_id": "term-1", "status": "done"})).unwrap().unwrap();
        r.engine.reread("main").await;
        path
    }

    impl Rig {
        /// The source restarted over the same state directory: a new
        /// service with the same configuration, the terminal bound again
        /// as the binder bound it, the conversation's record where it was.
        fn restarted(self) -> Rig {
            let c1 = ConversationId::from("c_1");
            let (bind, path) = {
                let inner = self.svc.inner.lock().unwrap();
                (inner.bindings[&self.id].clone(), inner.convs[&c1].path.clone())
            };
            let svc = AgentService::new(self.engine.clone(), self.svc.cfg.clone());
            {
                let mut inner = svc.inner.lock().unwrap();
                inner.convs.insert(c1, Conv { agent: bind.agent, session_id: "s1".into(), path, parent: None, terminal: Some(self.id.clone()), binding: bind.token.clone(), reader: None, turn_runs: false, signed_out: false });
                inner.bindings.insert(self.id.clone(), bind);
            }
            self.engine.republish();
            Rig { svc, ..self }
        }
    }

    /// Codex's queued question whose turn ended, put away with its
    /// `dismiss` option: nothing is typed or pressed, the answer is taken
    /// (`sent`, confirmed) and the request leaves; it stays away over a
    /// restart of the source (the mark in the state directory), and an
    /// answer to it after that is refused with nothing typed. The next turn
    /// begins: the mark is forgotten, and that turn's own dropped question
    /// is offered again. Before: `dismiss` was no option (answered as a
    /// message: refused `option_gone`).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_dismissed_lapsed_question_leaves_and_stays_away_until_the_next_turn() {
        let r = rig_for("codex", "done", true).await;
        let path = lapsed_record(&r, r#"[{"title": "Fruit — Pick a fruit", "options": ["Apple", "Pear"]}]"#).await;
        let (_w, _q) = r.watch().await;
        let req = r.the_request().await;
        assert_eq!((req.lapsed.clone(), req.option("dismiss").map(|o| o.kind.clone())), (Some(LapseReason::TurnEnded), Some(OptionKind::Dismiss)), "{req:?}");
        // With answers: refused, nothing typed, the card stays.
        let mut with = r.answering(req.id.clone(), "dismiss");
        with.answer.as_mut().unwrap().answers = vec![answer_item(&req.questions[0], Some(0), None)];
        assert_eq!(r.svc.answer(&with).await.err().as_ref().and_then(reason).as_deref(), Some("option_gone"));
        assert_eq!(r.poll().0.requests.iter().map(|q| q.id.clone()).collect::<Vec<_>>(), [req.id.clone()]);
        // Alone: taken, nothing reaches the agent, the request leaves.
        let out = r.answer_with(req.id.clone(), "dismiss").await.unwrap();
        assert_eq!((out.outcome, out.reason, out.confirmed), (AnswerOutcome::Sent, None, Some(true)));
        assert!(r.typed().is_empty(), "{:?}", r.typed());
        assert!(r.poll().0.requests.is_empty(), "{:?}", r.poll().0.requests);
        let file = r.svc.cfg.dismissed_file.clone().unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), r#"[{"conversation_id":"c_1","turn_id":"turn:t1"}]"#);

        // The source restarts: still away; an answer to it is refused, nothing typed.
        let r = r.restarted();
        let (_w, _q) = r.watch().await;
        Rig::screen_rpc(r.svc.clone(), r.id.clone()).await;
        assert!(r.poll().0.requests.is_empty(), "{:?}", r.poll().0.requests);
        let q = req.questions[0].clone();
        let e = r.svc.answer(&r.answering_all(req.id.clone(), vec![answer_item(&q, Some(1), None)])).await.expect_err("no longer offered");
        assert_eq!(reason(&e).as_deref(), Some("request_gone"), "{e:?}");
        assert!(r.typed().is_empty(), "{:?}", r.typed());

        // The next turn begins (typed in the terminal): the mark goes. It
        // asks a question of its own and ends: offered.
        let rec = |t: &str, p: Value| json!({"timestamp": "2026-01-01T00:01:00Z", "type": t, "payload": p});
        super::sub_agent_tests::append(&path, &[
            rec("event_msg", json!({"type": "task_started", "turn_id": "t2"})),
            rec("event_msg", json!({"type": "item_completed", "turn_id": "t2", "item": {"type": "UserMessage", "id": "u2", "content": [{"type": "text", "text": "ask again"}]}})),
        ]);
        r.poll();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "[]");
        let asks = json!({"questions": [{"title": "Shape — Pick a shape", "options": ["Circle", "Square"]}]});
        super::sub_agent_tests::append(&path, &[
            rec("response_item", json!({"type": "function_call", "name": "request_user_input_async", "arguments": asks.to_string(), "call_id": "call_s"})),
            rec("response_item", json!({"type": "function_call_output", "call_id": "call_s", "output": "{\"accepted\":true}"})),
            rec("event_msg", json!({"type": "task_complete", "turn_id": "t2"})),
        ]);
        let again = r.the_request().await;
        assert_eq!((again.lapsed, again.questions.iter().map(|q| q.text.as_str()).collect::<Vec<_>>()), (Some(LapseReason::TurnEnded), vec!["Shape — Pick a shape"]));
        assert_ne!(again.id, req.id);
    }

    /// `codex resume`: a new process holds a conversation whose last turn
    /// ended with queued questions unanswered (the turn began before the
    /// process started). The card is offered to it as to the process that
    /// asked, with `lapsed` and `dismiss`, answerable: Codex does not ask
    /// them again, and the card says they lapsed and can be put away.
    /// Before: no `lapsed`, no `dismiss`.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_resumed_codex_is_offered_the_questions_its_last_turn_dropped() {
        let r = rig_for("codex", "done", true).await;
        let start = agents::unix_ms_from_rfc3339("2026-06-01T00:00:00Z");
        r.svc.inner.lock().unwrap().bindings.get_mut(&r.id).unwrap().times.started_at = start;
        lapsed_record(&r, r#"[{"title": "Fruit — Pick a fruit", "options": ["Apple", "Pear"]}, {"title": "Name — Type a name"}]"#).await;
        let (_w, _q) = r.watch().await;
        let req = r.the_request().await;
        let reader = r.svc.inner.lock().unwrap().convs[&ConversationId::from("c_1")].reader.clone().unwrap();
        let began = reader.lock().unwrap().follower.as_ref().unwrap().projection().current_turn().and_then(|t| t.started_at.clone());
        assert!(began_before(began.as_deref(), start), "the turn began before the process: {began:?}");
        assert_eq!((req.lapsed.clone(), req.unavailable, req.questions.len()), (Some(LapseReason::TurnEnded), None, 2), "{req:?}");
        assert_eq!(req.options.iter().map(|o| o.id.as_str()).collect::<Vec<_>>(), ["submit", "dismiss"]);
        assert!(r.poll().1.allows(REQUEST_ANSWER));
    }

    /// A read that overlaps an answer is not recorded even when it is
    /// recorded after the answer has ended: one begun before the answer
    /// (it shows the dialog) and one begun while its keys go (the selection
    /// moved) would publish the request answered again for a moment. The
    /// first read recorded is the one made once the answer has ended.
    /// Before: both were recorded.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_read_that_overlaps_an_answer_is_not_recorded_after_it() {
        let r = codex_waits_in(&hooks::prompt(0)).await;
        let request = r.shown_request().await;
        let recorded = |r: &Rig| r.svc.inner.lock().unwrap().screens.get(&r.id).and_then(|o| o.request.clone()).map(|(id, _)| id);
        assert_eq!(recorded(&r), Some(request.clone()));
        let adm = r.answering(request.clone(), "o2");
        let read = || r.svc.read_screen(&adm.terminal, &adm.session, &adm.native, adm.reader.unwrap());
        let before = read().await.unwrap();
        r.fb.control("fake.hold", &json!({"kind": "agent.input"})).unwrap().unwrap();
        let (svc, answering) = (r.svc.clone(), r.answering(request.clone(), "o2"));
        let answer = tokio::spawn(async move { svc.answer(&answering).await });
        r.typed_count(1).await;
        let during = read().await.unwrap();
        r.fb.control("fake.release", &json!({})).unwrap().unwrap();
        assert_eq!(answer.await.unwrap().map(|a| a.confirmed).map_err(|e| reason(&e)), Ok(Some(true)));
        assert_eq!(r.pressed(), ["down", "enter"]);
        assert_eq!(recorded(&r), None, "the read after the answer: the dialog went");
        for (what, (state, begun)) in [("begun before the answer", before), ("begun while its keys went", during)] {
            r.svc.observe(&r.id, Some(&adm.token), state, begun, None, 0);
            assert_eq!(recorded(&r), None, "{what}");
        }
    }

    /// The backend reports the answered dialog's `blocked` for a moment
    /// after Yahui's own answer made the dialog go (the read after its keys
    /// shows the input box). That report is the dialog's, not a prompt the
    /// agent waits at: from the gate's release until the backend reports
    /// again, background reads included, Send is on and the record's open
    /// question call is no request. Any report after it counts, `blocked`
    /// again too: then `at_terminal_prompt` and the record's question.
    /// Codex's hook prompt answered by the arrow and Enter (hand-written
    /// screens and record). Before: `at_terminal_prompt` and the record's
    /// question from the gate's release on.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_answered_dialogs_blocked_is_no_prompt_until_the_backend_reports_again() {
        let r = codex_waits_in(&hooks::prompt(0)).await;
        let ts = "2026-01-01T00:00:00Z";
        let sid = "0199a0a0-0000-7000-8000-00000000000a";
        let rec = |t: &str, p: Value| json!({"timestamp": ts, "type": t, "payload": p}).to_string();
        let ask = json!({"questions": [{"id": "color", "question": "Which color?", "options": [{"label": "Red"}, {"label": "Green"}]}]});
        let lines = [
            rec("session_meta", json!({"id": sid, "source": "cli", "cwd": "/w", "cli_version": "0.177.0", "originator": "codex_cli_rs", "timestamp": ts})),
            rec("event_msg", json!({"type": "task_started", "turn_id": "t1"})),
            rec("event_msg", json!({"type": "item_completed", "turn_id": "t1", "item": {"type": "UserMessage", "id": "u1", "content": [{"type": "text", "text": "ask me"}]}})),
            rec("response_item", json!({"type": "function_call", "name": "request_user_input", "arguments": ask.to_string(), "call_id": "call_10"})),
        ];
        let path = r._dir.path().join(format!("rollout-2026-01-01T00-00-00-{sid}.jsonl"));
        std::fs::write(&path, lines.join("\n") + "\n").unwrap();
        r.svc.inner.lock().unwrap().convs.get_mut(&ConversationId::from("c_1")).unwrap().path = Some(path);
        let idle = "› Ask Codex to do anything\n\n  GPT-6-Luna low · ~/w\n  ← for agents · ? for shortcuts\n";
        r.set_screen(json!({"after": idle}));
        let (_w, _q) = r.watch().await;
        let request = r.shown_request().await;
        let (live, caps) = r.poll();
        assert_eq!(live.requests.iter().map(|q| q.id.clone()).collect::<Vec<_>>(), [request.clone()]);
        assert_eq!(caps.unavailable.get(PROMPT_SUBMIT), Some(&UnavailableReason::RequestPending));

        // Admitted (the gate taken), answered, the gate released as the
        // dispatch releases it with the command's result.
        let cmd = r.gate("cmd-ans");
        let out = r.answer_with(request.clone(), "o2").await.unwrap();
        assert_eq!((out.outcome, out.confirmed), (AnswerOutcome::Sent, Some(true)));
        assert_eq!(r.pressed(), ["down", "enter"]);
        r.svc.finish(&r.id, &cmd, Delivered::Settled);
        let published = |r: &Rig| {
            let (live, caps) = r.poll();
            (live.requests.iter().map(|q| q.id.clone()).collect::<Vec<_>>(), caps.unavailable.get(PROMPT_SUBMIT).copied(), caps.allows(PROMPT_SUBMIT))
        };
        let mut seen = Vec::new();
        for _ in 0..3 {
            r.svc.screen_tick().await;
            seen.push(published(&r));
        }
        assert!(seen.iter().all(|s| *s == (vec![], None, true)), "{seen:?}");

        // The backend reports again, `blocked` (a new report): a prompt the
        // agent waits at, and the record's open call is its question.
        r.fb.control("fake.set_terminal", &json!({"session": "main", "terminal_id": "term-1", "status": "blocked"})).unwrap().unwrap();
        r.engine.reread("main").await;
        r.svc.screen_tick().await;
        let (ids, why, on) = published(&r);
        assert_eq!((ids.len(), why, on), (1, Some(UnavailableReason::AtTerminalPrompt), false), "{ids:?}");
        assert_ne!(ids[0], request, "the record's question, not the dialog answered");
    }
}

#[cfg(test)]
mod screen_queue_tests {
    use super::*;
    use yahui_agents::screen::Screen;

    fn fixture(agent: &str, name: &str) -> Screen {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../yahui-agents/tests/fixtures/screens").join(agent).join(name);
        let raw = std::fs::read_to_string(&p).unwrap();
        if name.ends_with(".ansi") {
            Screen::from_ansi(&raw)
        } else {
            Screen::from_text(&raw)
        }
    }

    /// Claude Code's records own its queue: a working terminal whose screen
    /// shows held rows (or anything drawn like them) adds nothing to an
    /// empty record queue. Before: the screen's rows were published as
    /// `screen:{i}`. agy, with no record queue, still reads its screen,
    /// whatever the terminal's status says. Before: only while the status
    /// was `working` (Herdr's `done` over held rows emptied the queue).
    #[test]
    fn the_screen_fills_the_queue_only_where_no_record_owns_it() {
        let claude = agents::find("claude").unwrap();
        let screen = fixture("claude", "queued-two.ansi");
        assert!(!(claude.queue.unwrap())(&screen).is_empty(), "the fixture shows held rows");
        assert!(screen_held(claude, &screen, &[]).is_empty());
        let agy = agents::find("agy").unwrap();
        let screen = fixture("agy", "queued.txt");
        let held = screen_held(agy, &screen, &[]);
        assert_eq!(held.len(), 1, "{held:?}");
        assert_eq!(held[0].id, "screen:0");
    }

    /// A held row agy shows cut is the prompt Yahui delivered there while
    /// the record does not show it: its command and whole text. Once a user
    /// message after its delivery holds it (alone, or as a line of the
    /// message agy sends held ones on as), it is let go, and the same cut
    /// row is only a cut start. Before: every row was its screen text.
    #[test]
    fn a_cut_row_is_the_delivered_prompt_the_record_does_not_show() {
        const TIDY: &str = "Tidy the drawer: pens on the left, pencils in the middle, erasers on the right, and the clips in the small tin box.";
        let agy = agents::find("agy").unwrap();
        let screen = fixture("agy", "v164-queued-cut-71.txt");
        let user = |t: &str| ItemBody::UserMessage(UserMessage { blocks: vec![Block::Text { body: Body::inline(t.to_owned()) }], delivery: None, command_id: None });
        let mut p = yahui_agents::Projection::new("g");
        p.upsert("u1", 10, None, user(TIDY));
        let mut ds = vec![DeliveredAt { prompt: DeliveredPrompt { command_id: CommandId::from("c-tidy"), text: TIDY.into() }, after: Some(10) }];
        let_go_recorded(&p, &mut ds);
        assert_eq!(ds.len(), 1, "an earlier message with the same text is not it");
        let held = screen_held(agy, &screen, &ds.iter().map(|d| d.prompt.clone()).collect::<Vec<_>>());
        assert_eq!((held[0].command_id.as_ref().map(|c| c.as_str()), held[0].text.text.as_deref(), held[0].text_cut), (Some("c-tidy"), Some(TIDY), false));
        p.upsert("u2", 20, None, user(&format!("Water the plants.\n{TIDY}")));
        let_go_recorded(&p, &mut ds);
        assert!(ds.is_empty());
        let held = screen_held(agy, &screen, &[]);
        assert_eq!((held[0].command_id.as_ref(), held[0].text_cut), (None, true));
    }
}

#[cfg(test)]
mod sub_agent_tests {
    //! A Claude Code parent with a background sub-agent and background
    //! shells, read as the source reads it (03.03 §7.1): the live tasks hold
    //! the sub-agent and the shells, the main session's (also after their
    //! end) and the sub-agent's while unfinished (`parent_task_id` its
    //! agent's task); each interim report makes the sub-agent
    //! `waiting_background`, a new record of its own runs it again; the
    //! final report finishes it, and the shells it left running end with it;
    //! work begun before the bound process started, and a shell begun before
    //! the process last said none runs, is `interrupted`. The main session's
    //! activity is its own. The shapes
    //! follow Claude Code 2.1.332 as observed on a synthetic test session
    //! (structure only): the parent's interim and final notifications carry
    //! the agent's id and `completed`, the interim one says it is waiting on
    //! its own background work; a sub-agent's shell starts only in its own
    //! file and ends there (a sidechain `isMeta` record) and, 2.1.337, in the
    //! parent's queue too; `TaskStop` on an
    //! agent records no end for its shells. Every record here is
    //! CONSTRUCTED with invented text, ids and times.
    use super::*;
    use serde_json::{json, Value};
    use std::io::Write as _;

    fn at(s: &str) -> i64 {
        agents::unix_ms_from_rfc3339(s).unwrap()
    }

    fn rec(uuid: &str, ts: &str, sidechain: bool, extra: Value) -> Value {
        let mut v = json!({"uuid": uuid, "parentUuid": null, "isSidechain": sidechain, "sessionId": "s1",
            "timestamp": ts, "cwd": "/w", "version": "2.1.0", "userType": "external"});
        if sidechain {
            v["agentId"] = json!("ag-1");
        }
        for (k, x) in extra.as_object().unwrap() {
            v[k] = x.clone();
        }
        v
    }

    pub(super) fn notified(uuid: &str, ts: &str, sidechain: bool, text: &str) -> Value {
        let mut extra = json!({"type": "user", "origin": {"kind": "task-notification", "producer": "session-task"},
            "message": {"role": "user", "content": text}});
        if sidechain {
            extra["isMeta"] = json!(true);
        }
        rec(uuid, ts, sidechain, extra)
    }

    pub(super) fn append(path: &std::path::Path, vals: &[Value]) {
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(path).unwrap();
        for v in vals {
            writeln!(f, "{v}").unwrap();
        }
    }

    /// The parent's report of agent `ag-1`; `interim`: it waits on its own
    /// background work. Reports differ by their result, as real ones do.
    pub(super) fn agent_note(interim: bool, result: &str) -> String {
        let (summary, note) = if interim {
            ("is waiting on its own background work", "This agent stopped with background work of its own still running. It may resume on its own when that work completes or reports, and the same task-id notifies again if it does; the result below may be interim.")
        } else {
            ("finished", "Invented note.")
        };
        format!("<task-notification>\n<task-id>ag-1</task-id>\n<tool-use-id>toolu_agent</tool-use-id>\n<output-file>/tmp/example/ag-1.output</output-file>\n<status>completed</status>\n<summary>Agent \"Run the slow check\" {summary}</summary>\n<note>{note}</note>\n<result>{result}</result>\n</task-notification>")
    }

    pub(super) fn shell(uuid: &str, ts: &str, sidechain: bool, call: &str, task: &str) -> [Value; 2] {
        [
            rec(&format!("{uuid}a"), ts, sidechain, json!({"type": "assistant", "message": {"id": format!("m-{uuid}"), "model": "x", "role": "assistant", "stop_reason": "tool_use",
                "content": [{"type": "tool_use", "id": call, "name": "Bash", "input": {"command": "sleep 600", "description": "Slow check", "run_in_background": true}}]}})),
            rec(&format!("{uuid}r"), ts, sidechain, json!({"type": "user", "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": call, "is_error": false, "content": format!("Command running in background with ID: {task}.")}]},
                "toolUseResult": {"stdout": "", "stderr": "", "interrupted": false, "isImage": false, "noOutputExpected": false, "backgroundTaskId": task}})),
        ]
    }

    /// The parent's `TaskStop` of agent `ag-1` at `ts`, and its result.
    fn stop(ts: &str) -> [Value; 2] {
        [
            rec("a3", ts, false, json!({"type": "assistant", "message": {"id": "m3", "model": "x", "role": "assistant", "stop_reason": "tool_use",
                "content": [{"type": "tool_use", "id": "toolu_stop", "name": "TaskStop", "input": {"task_id": "ag-1"}}]}})),
            rec("r3", ts, false, json!({"type": "user", "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "toolu_stop", "content": "Successfully stopped task"}]},
                "toolUseResult": {"message": "Successfully stopped task", "task_id": "ag-1", "task_type": "local_agent", "command": "Run the slow check"}})),
        ]
    }

    /// The parent's `SendMessage` at `ts` that resumes agent `ag-1`, and
    /// its result.
    fn resume(ts: &str) -> [Value; 2] {
        [
            rec("a4", ts, false, json!({"type": "assistant", "message": {"id": "m4", "model": "x", "role": "assistant", "stop_reason": "tool_use",
                "content": [{"type": "tool_use", "id": "toolu_send", "name": "SendMessage", "input": {"to": "ag-1", "message": "Go on.", "summary": "go on", "type": "message", "recipient": "ag-1", "recipient_kind": "agent", "content": "Go on."}}]}})),
            rec("r4", ts, false, json!({"type": "user", "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "toolu_send", "content": "Resuming agent ag-1"}]},
                "toolUseResult": {"success": true, "message": "Resuming agent ag-1", "pin": {"id": "ag-1", "name": "Run the slow check", "ref": "ag-1"}, "resumedAgentId": "ag-1", "revivedAgentId": "ag-1"}})),
        ]
    }

    /// The end of shell `task` (call `call`) as its starter's record has it.
    fn shell_end(uuid: &str, ts: &str, sidechain: bool, call: &str, task: &str) -> Value {
        notified(uuid, ts, sidechain, &format!("A background task you started has finished.\n\n<task-notification>\n<task-id>{task}</task-id>\n<tool-use-id>{call}</tool-use-id>\n<output-file>/tmp/example/{task}.output</output-file>\n<status>completed</status>\n<summary>Background command \"Slow check\" completed (exit code 0)</summary>\n</task-notification>"))
    }

    pub(super) fn answer(uuid: &str, ts: &str, sidechain: bool, text: &str) -> Value {
        rec(uuid, ts, sidechain, json!({"type": "assistant", "message": {"id": format!("m-{uuid}"), "model": "x", "role": "assistant", "stop_reason": "end_turn", "content": [{"type": "text", "text": text}]}}))
    }

    pub(super) fn prompt(uuid: &str, ts: &str, text: &str) -> Value {
        rec(uuid, ts, false, json!({"type": "user", "origin": {"kind": "human"}, "message": {"role": "user", "content": text}}))
    }

    /// The main session's call of `command` (`Bash`, in the foreground),
    /// with no result yet.
    pub(super) fn call(uuid: &str, ts: &str, id: &str, command: &str) -> Value {
        rec(uuid, ts, false, json!({"type": "assistant", "message": {"id": format!("m-{uuid}"), "model": "x", "role": "assistant", "stop_reason": "tool_use",
            "content": [{"type": "tool_use", "id": id, "name": "Bash", "input": {"command": command}}]}}))
    }

    /// The parent's prompt and its background launch of agent `ag-1`.
    pub(super) fn launch() -> [Value; 3] {
        launch_at(["2026-01-01T00:00:00.000Z", "2026-01-01T00:00:01.000Z", "2026-01-01T00:00:01.020Z"])
    }

    /// [`launch`] at the times `ts`: the prompt, the call, its result.
    pub(super) fn launch_at(ts: [&str; 3]) -> [Value; 3] {
        [
            prompt("u1", ts[0], "run the slow check in a sub-agent, and the build here"),
            rec("a1", ts[1], false, json!({"type": "assistant", "message": {"id": "m1", "model": "x", "role": "assistant", "stop_reason": "tool_use",
                "content": [{"type": "tool_use", "id": "toolu_agent", "name": "Agent", "input": {"description": "Run the slow check", "prompt": "run it", "subagent_type": "general-purpose", "run_in_background": true}}]}})),
            rec("r1", ts[2], false, json!({"type": "user", "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "toolu_agent", "content": "Async agent launched"}]},
                "toolUseResult": {"isAsync": true, "status": "async_launched", "agentId": "ag-1", "description": "Run the slow check", "resolvedModel": "x", "outputFile": "/tmp/example/ag-1.output"}})),
        ]
    }

    /// The parent's file and its sub-agent's, in a new folder.
    pub(super) fn files() -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let parent = dir.path().join("s1.jsonl");
        let child = dir.path().join("s1").join("subagents").join("agent-ag-1.jsonl");
        std::fs::create_dir_all(child.parent().unwrap()).unwrap();
        (dir, parent, child)
    }

    fn terminal(state: &str) -> Terminal {
        Terminal {
            id: "term-1".into(),
            runtime_id: "rt-1".into(),
            lifecycle: yahui_protocol::catalog::Lifecycle::Live,
            parent_terminal_id: None,
            cwd: None,
            title: None,
            name: None,
            status: Some(TerminalStatus { state: state.into(), reason: None, source: StatusSource::ProgramReported, observed_at: "2026-01-01T00:00:00Z".into(), extra: Default::default() }),
            agent: None,
            active_conversation_id: None,
            chat_binding: ChatBinding::unavailable(0.into(), "no_agent"),
            write_gate: WriteGate::Free,
            conversation_title: None,
            transcript_state: TranscriptState::Unsupported,
            capabilities: Vec::new(),
            busy: None,
            launch: None,
            muted: false,
            revision: 0.into(),
            extra: Default::default(),
        }
    }

    fn reader(path: &std::path::Path) -> Reader {
        let def = agents::find("claude").unwrap();
        Reader {
            follower: Some(agents::follower(def, path, "s1", "g".into())),
            base: "g".into(),
            watches: Vec::new(),
            surface: None,
            revision: 0,
            header: None,
            live: None,
            capabilities: Capabilities::default(),
            children: Default::default(),
            launched: HashMap::new(),
            child_work: ChildWork::default(),
            built: None,
            status_seen_at: String::new(),
            live_builds: 0,
            last_used: Instant::now(),
        }
    }

    /// Reads what is new, as `advance` does, and returns the live state
    /// with the backend saying idle; `process_start`: when the bound
    /// process started (Unix ms).
    fn live(r: &mut Reader, process_start: Option<i64>) -> LiveState {
        live_with(r, ProcessTimes { started_at: process_start, no_shell_since: None })
    }

    /// [`live`] with what the bound process wrote about its work.
    fn live_with(r: &mut Reader, process: ProcessTimes) -> LiveState {
        let def = agents::find("claude").unwrap();
        let _ = r.follower.as_mut().unwrap().poll().unwrap();
        let children = r.follower.as_ref().map(Follower::children).unwrap_or_default();
        r.child_work.open(def, &r.follower.as_ref().unwrap().projection().facts().tasks, &children, process);
        r.child_work.read();
        let turn_runs = main_turn_runs(r.follower.as_ref(), process.started_at);
        let inputs = LiveInputs { status: Some(terminal("idle").status), children, process, ..LiveInputs::default() };
        AgentService::live_of(r, &inputs, turn_runs).unwrap()
    }

    /// The listed tasks: (id, state, owner's id).
    fn tasks(l: &LiveState) -> Vec<(&str, TaskState, Option<&str>)> {
        l.tasks.iter().map(|t| (t.id.as_str(), t.state.clone(), t.parent_task_id.as_ref().map(|p| p.as_str()))).collect()
    }

    fn agent(l: &LiveState) -> &Task {
        l.tasks.iter().find(|t| t.kind == TaskKind::BackgroundAgent).expect("the agent's task")
    }

    fn task<'a>(l: &'a LiveState, id: &str) -> &'a Task {
        l.tasks.iter().find(|t| t.id.as_str() == id).unwrap_or_else(|| panic!("{id}: {:?}", l.tasks))
    }

    /// The sub-agent waits after each interim report and runs again by its
    /// own record; its shells are tasks it owns, listed until they end by
    /// their own end record or with it, while the main session's shell
    /// stays listed after its end. Before: the shells were not listed, and
    /// a second interim report left the agent running (the report applied
    /// only once).
    #[test]
    fn a_sub_agent_waits_after_every_interim_report_and_its_shells_are_tasks() {
        let (_dir, parent, child) = files();
        append(&parent, &launch());
        // The main session's own background shell, and the sub-agent's.
        append(&parent, &shell("p", "2026-01-01T00:00:02.000Z", false, "toolu_main", "bsh-main"));
        append(&parent, &[answer("a2", "2026-01-01T00:00:03.000Z", false, "Both run.")]);
        append(&child, &shell("c", "2026-01-01T00:00:02.000Z", true, "toolu_shell", "bsh-1"));
        append(&child, &[answer("c3", "2026-01-01T00:00:03.000Z", true, "Waiting on the check.")]);

        let mut r = reader(&parent);
        let l = live(&mut r, None);
        assert_eq!(l.activity.state, ActivityState::Idle, "the main session is idle: {:?}", l.activity);
        let id = agent(&l).id.as_str().to_owned();
        assert_eq!(
            tasks(&l),
            [("toolu_agent", TaskState::Running, None), ("bsh-main", TaskState::Running, None), ("bsh-1", TaskState::Running, Some(id.as_str()))],
            "{:?}",
            l.tasks
        );
        let s = task(&l, "bsh-1");
        assert_eq!((s.kind.clone(), s.launched_by.as_ref(), s.child_conversation.as_ref()), (TaskKind::BackgroundShell, None, None));

        // The first interim report.
        // The main session takes each report in a turn of its own and answers.
        append(&parent, &[notified("n1", "2026-01-01T00:00:04.000Z", false, &agent_note(true, "First interim result.")), answer("a3", "2026-01-01T00:00:04.500Z", false, "It waits.")]);
        let l = live(&mut r, None);
        assert_eq!(l.activity.state, ActivityState::Idle);
        assert_eq!(agent(&l).state, TaskState::WaitingBackground);
        assert_eq!(task(&l, "bsh-1").state, TaskState::Running, "the work it waits on runs");

        // A new record of its own (its shell's end): it runs again.
        append(&child, &[shell_end("c4", "2026-01-01T00:10:00.000Z", true, "toolu_shell", "bsh-1")]);
        let l = live(&mut r, None);
        assert_eq!(agent(&l).state, TaskState::Running);
        assert!(l.tasks.iter().all(|t| t.id.as_str() != "bsh-1"), "an ended sub-agent shell is not listed: {:?}", l.tasks);

        // It starts another shell and reports again: it waits again.
        append(&child, &shell("c5", "2026-01-01T00:10:01.000Z", true, "toolu_shell2", "bsh-2"));
        append(&child, &[answer("c6", "2026-01-01T00:10:02.000Z", true, "Waiting on the second check.")]);
        append(&parent, &[notified("n2", "2026-01-01T00:10:05.000Z", false, &agent_note(true, "Second interim result.")), answer("a4", "2026-01-01T00:10:05.500Z", false, "It waits again.")]);
        let l = live(&mut r, None);
        assert_eq!(agent(&l).state, TaskState::WaitingBackground, "{:?}", l.tasks);
        assert_eq!(task(&l, "bsh-2").state, TaskState::Running);

        // The final report: the shell it left running ends with it.
        append(&parent, &[notified("n3", "2026-01-01T00:20:00.000Z", false, &agent_note(false, "Final result.")), answer("a5", "2026-01-01T00:20:00.500Z", false, "It is done.")]);
        let l = live(&mut r, None);
        let a = agent(&l);
        assert_eq!((a.state.clone(), a.ended_at.as_deref()), (TaskState::Completed, Some("2026-01-01T00:20:00.000Z")));
        assert_eq!(tasks(&l), [("toolu_agent", TaskState::Completed, None), ("bsh-main", TaskState::Running, None)], "{:?}", l.tasks);
        // Its records are no longer read: nothing changes.
        assert!(r.child_work.open.is_empty());
        assert_eq!(tasks(&live(&mut r, None)), tasks(&l));

        // The main session's shell ends by its own end record, and stays
        // listed.
        append(&parent, &[shell_end("n4", "2026-01-01T00:30:00.000Z", false, "toolu_main", "bsh-main")]);
        assert_eq!(task(&live(&mut r, None), "bsh-main").state, TaskState::Completed);
    }

    /// `TaskStop` on a sub-agent stops it, and with it the three shells it
    /// started: they are no longer listed. Resumed later, it runs again and
    /// those shells stay ended (their records still have no end, and they
    /// began before its stop); a shell it starts then is listed, by a
    /// reader started again too. Before: the shells were not listed at all.
    #[test]
    fn stopping_a_sub_agent_ends_the_shells_it_started() {
        let (_dir, parent, child) = files();
        append(&parent, &launch());
        for n in 1..=3 {
            append(&child, &shell(&format!("c{n}"), "2026-01-01T00:00:02.000Z", true, &format!("toolu_shell{n}"), &format!("bsh-{n}")));
        }
        let mut r = reader(&parent);
        let l = live(&mut r, None);
        assert_eq!(l.tasks.iter().filter(|t| t.kind == TaskKind::BackgroundShell && t.state == TaskState::Running).count(), 3, "{:?}", l.tasks);

        let stop_at = "2026-01-01T00:05:00.000Z";
        append(&parent, &stop(stop_at));
        let l = live(&mut r, None);
        let a = agent(&l);
        assert_eq!((a.state.clone(), a.ended_at.as_deref()), (TaskState::Stopped, Some(stop_at)));
        assert_eq!(tasks(&l), [("toolu_agent", TaskState::Stopped, None)], "{:?}", l.tasks);
        assert_eq!(tasks(&live(&mut reader(&parent), None)), tasks(&l), "a reader started again");

        // `SendMessage` resumes it; it writes a record of its own.
        append(&parent, &resume("2026-01-01T00:06:00.000Z"));
        append(&child, &[answer("c9", "2026-01-01T00:06:01.000Z", true, "Going on.")]);
        let start = Some(at("2026-01-01T00:00:00.000Z"));
        let l = live(&mut r, start);
        assert!(r.child_work.open.contains_key("ag-1"), "its records are read again");
        assert_eq!(tasks(&l), [("toolu_agent", TaskState::Running, None)], "{:?}", l.tasks);
        // A shell it starts now is listed.
        append(&child, &shell("c10", "2026-01-01T00:06:02.000Z", true, "toolu_shell4", "bsh-4"));
        let l = live(&mut r, start);
        assert_eq!(tasks(&l), [("toolu_agent", TaskState::Running, None), ("bsh-4", TaskState::Running, Some("toolu_agent"))], "{:?}", l.tasks);
        // A reader started again lists the same: the stop is in the
        // parent's record.
        let mut again = reader(&parent);
        assert_eq!(tasks(&live(&mut again, start)), tasks(&l));
    }

    /// A sub-agent stopped and resumed between two reads (both in the
    /// parent's record when it is next read), its own file unchanged: the
    /// shells it started before the stop ended with that run and are no
    /// longer listed, and it runs; a reader started again lists the same.
    /// Before: those shells stayed listed as running, since a sub-agent's
    /// shells were listed again only when its own file changed.
    #[test]
    fn a_stop_and_resume_between_two_reads_ends_the_shells_from_before() {
        let (_dir, parent, child) = files();
        append(&parent, &launch());
        for n in 1..=2 {
            append(&child, &shell(&format!("c{n}"), "2026-01-01T00:00:02.000Z", true, &format!("toolu_shell{n}"), &format!("bsh-{n}")));
        }
        let mut r = reader(&parent);
        let l = live(&mut r, None);
        assert_eq!(l.tasks.iter().filter(|t| t.kind == TaskKind::BackgroundShell && t.state == TaskState::Running).count(), 2, "{:?}", l.tasks);

        append(&parent, &stop("2026-01-01T00:05:00.000Z"));
        append(&parent, &resume("2026-01-01T00:06:00.000Z"));
        let l = live(&mut r, None);
        assert!(r.child_work.open.contains_key("ag-1"), "its records are still read");
        assert_eq!(tasks(&l), [("toolu_agent", TaskState::Running, None)], "{:?}", l.tasks);
        assert_eq!(tasks(&live(&mut reader(&parent), None)), tasks(&l), "a reader started again");
    }

    /// A `queue-operation` of the parent at `ts`: `op` with `content`.
    fn queued(op: &str, ts: &str, content: &str, extra: Value) -> Value {
        let mut v = json!({"type": "queue-operation", "operation": op, "timestamp": ts, "sessionId": "s1", "content": content});
        for (k, x) in extra.as_object().unwrap() {
            v[k] = x.clone();
        }
        v
    }

    /// A sub-agent's shell starts only in its own record, and its end is in
    /// the parent's too (Claude Code 2.1.337: a queued `completed`, then
    /// removed as delivered to the agent; the `killed` queued at exit, never
    /// taken). Either end in the parent's record leaves the shell out while
    /// the sub-agent's own record has no end, and a reader started again,
    /// which opens the sub-agent's record after reading the parent's, lists
    /// the same. Before: both shells stayed listed as running.
    #[test]
    fn a_sub_agents_shell_ends_by_the_parents_record() {
        let (_dir, parent, child) = files();
        append(&parent, &launch());
        append(&child, &shell("c1", "2026-01-01T00:00:02.000Z", true, "toolu_shell1", "bsh-1"));
        append(&child, &shell("c2", "2026-01-01T00:00:02.500Z", true, "toolu_shell2", "bsh-2"));
        append(&child, &[answer("c3", "2026-01-01T00:00:03.000Z", true, "Waiting on the checks.")]);
        append(&parent, &[notified("n1", "2026-01-01T00:00:04.000Z", false, &agent_note(true, "Interim result.")), answer("a2", "2026-01-01T00:00:04.500Z", false, "It waits.")]);
        let mut r = reader(&parent);
        let l = live(&mut r, None);
        let owner = Some("toolu_agent");
        assert_eq!(
            tasks(&l),
            [("toolu_agent", TaskState::WaitingBackground, None), ("bsh-1", TaskState::Running, owner), ("bsh-2", TaskState::Running, owner)],
            "{:?}",
            l.tasks
        );

        // The first shell completes: its end is in the parent's queue; the
        // sub-agent's own record has not been written since.
        let done = "<task-notification>\n<task-id>bsh-1</task-id>\n<tool-use-id>toolu_shell1</tool-use-id>\n<output-file>/tmp/example/bsh-1.output</output-file>\n<status>completed</status>\n<summary>Background command \"Slow check\" completed (exit code 0)</summary>\n</task-notification>";
        append(&parent, &[queued("enqueue", "2026-01-01T00:01:00.000Z", done, json!({})), queued("remove", "2026-01-01T00:01:00.020Z", done, json!({"reason": "delivered_to_agent"}))]);
        let l = live(&mut r, None);
        assert!(r.child_work.open.contains_key("ag-1"), "its records are still read");
        assert_eq!(tasks(&l), [("toolu_agent", TaskState::WaitingBackground, None), ("bsh-2", TaskState::Running, owner)], "{:?}", l.tasks);

        // "Exit and stop tasks": the `killed` queued for the other.
        let killed = "<task-notification>\n<task-id>bsh-2</task-id>\n<tool-use-id>toolu_shell2</tool-use-id>\n<output-file>/tmp/example/bsh-2.output</output-file>\n<status>killed</status>\n<summary>Background command \"Slow check\" was stopped</summary>\n</task-notification>";
        append(&parent, &[queued("enqueue", "2026-01-01T00:02:00.000Z", killed, json!({}))]);
        let l = live(&mut r, None);
        assert_eq!(tasks(&l), [("toolu_agent", TaskState::WaitingBackground, None)], "{:?}", l.tasks);
        assert_eq!(tasks(&live(&mut reader(&parent), None)), tasks(&l), "a reader started again");
    }

    /// Resumed after "exit and stop tasks", Claude Code writes `stopped` for
    /// the main session's shell (killed at exit) and the running agent only
    /// into the transcript (`queueTranscriptOnly`) and runs no turn: the
    /// record shows no main turn running in the new process, so neither the
    /// activity's `turn_id` nor the working correction goes by it. Before:
    /// the notices opened a turn that ran until the next prompt.
    #[test]
    fn notices_written_only_into_the_transcript_leave_no_turn_running() {
        let (_dir, parent, _child) = files();
        append(&parent, &launch());
        append(&parent, &shell("p", "2026-01-01T00:00:02.000Z", false, "toolu_main", "bsh-main"));
        append(&parent, &[answer("a2", "2026-01-01T00:00:03.000Z", false, "Both run.")]);
        let killed = "<task-notification>\n<task-id>bsh-main</task-id>\n<tool-use-id>toolu_main</tool-use-id>\n<output-file>/tmp/example/bsh-main.output</output-file>\n<status>killed</status>\n<summary>Background command \"Slow check\" was stopped</summary>\n</task-notification>";
        append(&parent, &[queued("enqueue", "2026-01-01T00:05:00.000Z", killed, json!({}))]);
        let stopped = |task: &str, call: Option<&str>| {
            let call = call.map(|c| format!("<tool-use-id>{c}</tool-use-id>\n")).unwrap_or_default();
            format!("<task-notification>\n<task-id>{task}</task-id>\n{call}<status>stopped</status>\n<summary>Invented summary</summary>\n<note>Invented note.</note>\n</task-notification>")
        };
        let resume = "2026-01-01T00:06:00.100Z";
        let (agent, main) = (stopped("ag-1", None), stopped("bsh-main", Some("toolu_main")));
        append(&parent, &[queued("enqueue", resume, &agent, json!({})), queued("enqueue", resume, &main, json!({}))]);
        let dequeue = json!({"type": "queue-operation", "operation": "dequeue", "timestamp": resume, "sessionId": "s1"});
        append(&parent, &[dequeue.clone(), dequeue]);
        for (uuid, text) in [("n1", &agent), ("n2", &main)] {
            append(&parent, &[rec(uuid, resume, false, json!({"type": "user", "origin": {"kind": "task-notification"}, "promptSource": "system",
                "queueTranscriptOnly": true, "queueSkipAttachments": true, "message": {"role": "user", "content": text}}))]);
        }
        let start = Some(at("2026-01-01T00:06:00.000Z"));
        let mut r = reader(&parent);
        let l = live(&mut r, start);
        assert!(!main_turn_runs(r.follower.as_ref(), start), "{:?}", r.follower.as_ref().unwrap().projection().current_turn());
        assert_eq!(l.activity.turn_id, None);
        assert_eq!(tasks(&l), [("toolu_agent", TaskState::Stopped, None), ("bsh-main", TaskState::Stopped, None)], "{:?}", l.tasks);
    }

    /// Work with no end that began before the bound process started is
    /// `interrupted`, with no end time; work begun after, and any while the
    /// start is not known, is as recorded. Before: it ran on.
    #[test]
    fn work_begun_before_the_process_started_is_interrupted() {
        let (_dir, parent, child) = files();
        append(&parent, &launch());
        append(&parent, &shell("p", "2026-01-01T00:00:02.000Z", false, "toolu_main", "bsh-main"));
        append(&parent, &[answer("a2", "2026-01-01T00:00:03.000Z", false, "Both run.")]);
        append(&child, &shell("c", "2026-01-01T00:00:02.000Z", true, "toolu_shell", "bsh-1"));

        let l = live(&mut reader(&parent), None);
        assert!(l.tasks.iter().all(|t| t.state == TaskState::Running), "{:?}", l.tasks);
        let l = live(&mut reader(&parent), Some(at("2026-01-01T00:00:00.000Z")));
        assert!(l.tasks.iter().all(|t| t.state == TaskState::Running), "{:?}", l.tasks);

        let mut r = reader(&parent);
        let l = live(&mut r, Some(at("2026-01-01T01:00:00.000Z")));
        for id in ["toolu_agent", "bsh-main"] {
            let t = task(&l, id);
            assert_eq!((t.state.clone(), t.ended_at.as_ref(), t.duration_ms), (TaskState::Interrupted, None, None), "{id}");
        }
        // Its own records are not read: nothing of it runs in this process.
        assert!(r.child_work.open.is_empty());
        assert!(l.tasks.iter().all(|t| t.id.as_str() != "bsh-1"), "{:?}", l.tasks);

        // A reader that listed the sub-agent's shell before the process
        // started again: the shell ended with the process before, and is
        // no longer listed; the main session's is, interrupted.
        let mut r = reader(&parent);
        assert_eq!(task(&live(&mut r, None), "bsh-1").state, TaskState::Running);
        let l = live(&mut r, Some(at("2026-01-01T01:00:00.000Z")));
        assert_eq!(tasks(&l), [("toolu_agent", TaskState::Interrupted, None), ("bsh-main", TaskState::Interrupted, None)], "{:?}", l.tasks);
        assert!(r.child_work.open.is_empty());

        // Resumed in the new process: it runs, its records are read, and
        // its shell from before is not listed (it ended with that process).
        append(&parent, &resume("2026-01-01T01:00:10.000Z"));
        let mut r = reader(&parent);
        let l = live(&mut r, Some(at("2026-01-01T01:00:00.000Z")));
        assert!(r.child_work.open.contains_key("ag-1"));
        assert_eq!(tasks(&l), [("toolu_agent", TaskState::Running, None), ("bsh-main", TaskState::Interrupted, None)], "{:?}", l.tasks);
    }

    /// A background shell with no end begun before the process last said no
    /// shell runs ended without a record: the main session's is
    /// `interrupted` with no end time, a sub-agent's is not listed; a shell
    /// begun after that word runs, the running sub-agent is untouched, and
    /// once the process says a shell runs again every shell is as recorded.
    /// Before: both shells ran on.
    #[test]
    fn a_shell_begun_before_the_process_said_none_runs_ended() {
        let (_dir, parent, child) = files();
        append(&parent, &launch());
        append(&parent, &shell("p", "2026-01-01T00:00:02.000Z", false, "toolu_main", "bsh-main"));
        append(&parent, &[answer("a2", "2026-01-01T00:00:03.000Z", false, "Both run.")]);
        append(&child, &shell("c", "2026-01-01T00:00:02.000Z", true, "toolu_shell", "bsh-1"));
        append(&child, &[answer("c3", "2026-01-01T00:00:03.000Z", true, "Waiting on the check.")]);
        let idle = ProcessTimes { started_at: Some(at("2026-01-01T00:00:00.000Z")), no_shell_since: Some(at("2026-01-01T00:05:00.000Z")) };
        let shell_runs = ProcessTimes { no_shell_since: None, ..idle };

        let mut r = reader(&parent);
        let l = live_with(&mut r, idle);
        assert_eq!(tasks(&l), [("toolu_agent", TaskState::Running, None), ("bsh-main", TaskState::Interrupted, None)], "{:?}", l.tasks);
        let m = task(&l, "bsh-main");
        assert_eq!((m.ended_at.as_ref(), m.duration_ms), (None, None));
        assert!(r.child_work.open.contains_key("ag-1"), "the sub-agent's records are still read");
        // A fresh reader lists the same.
        assert_eq!(tasks(&live_with(&mut reader(&parent), idle)), tasks(&l));

        // The process says a shell runs: every shell is as recorded.
        let id = agent(&l).id.as_str().to_owned();
        let all_run = [("toolu_agent", TaskState::Running, None), ("bsh-main", TaskState::Running, None), ("bsh-1", TaskState::Running, Some(id.as_str()))];
        assert_eq!(tasks(&live_with(&mut r, shell_runs)), all_run);

        // Shells begun after the word run.
        append(&parent, &[prompt("u2", "2026-01-01T00:06:00.000Z", "and the lint")]);
        append(&parent, &shell("q", "2026-01-01T00:06:01.000Z", false, "toolu_lint", "bsh-lint"));
        append(&parent, &[answer("a3", "2026-01-01T00:06:02.000Z", false, "Lint runs.")]);
        append(&child, &shell("d", "2026-01-01T00:06:01.000Z", true, "toolu_shell2", "bsh-2"));
        let l = live_with(&mut r, idle);
        assert_eq!(
            tasks(&l),
            [
                ("toolu_agent", TaskState::Running, None),
                ("bsh-lint", TaskState::Running, None),
                ("bsh-main", TaskState::Interrupted, None),
                ("bsh-2", TaskState::Running, Some(id.as_str())),
            ],
            "{:?}",
            l.tasks
        );
    }

    /// The record's main turn running, retrying after an API error: its
    /// `turn_id` and `retry` are published while the turn began in the
    /// bound process (or the process's start is not known), and neither
    /// when the process started after the turn began (that turn ended with
    /// the process before it). The activity is the terminal's as published
    /// (here idle): the live state never makes it working by itself.
    /// Before: a turn of the process before still published its `turn_id`
    /// and `retry`, and the live state made the activity working.
    #[test]
    fn turn_id_and_retry_go_by_the_main_turn_of_the_bound_process() {
        let (_dir, parent, _child) = files();
        append(&parent, &[
            prompt("u1", "2026-01-01T00:00:00.000Z", "build it"),
            rec("e1", "2026-01-01T00:00:01.000Z", false, json!({"type": "system", "subtype": "api_error", "level": "error",
                "error": {"status": 529, "error": {"type": "overloaded_error", "message": "Overloaded"}}, "retryInMs": 1500, "retryAttempt": 1, "maxRetries": 10})),
        ]);
        for (start, runs) in [(None, true), (Some("2025-12-31T23:59:00.000Z"), true), (Some("2026-01-01T00:00:00.500Z"), false)] {
            let l = live(&mut reader(&parent), start.map(at));
            assert_eq!(l.activity.state, ActivityState::Idle, "{start:?}");
            assert_eq!(l.activity.turn_id.is_some(), runs, "{start:?}: {:?}", l.activity);
            assert_eq!(l.retry.as_ref().map(|r| r.attempt), runs.then_some(Some(1)), "{start:?}: {:?}", l.retry);
        }
    }

    fn bare(id: &str, kind: TaskKind, state: TaskState, started: &str, ended: Option<&str>) -> Task {
        Task {
            id: TaskId::from(id),
            kind,
            state,
            title: None,
            agent: None,
            model: None,
            launched_by: None,
            parent_task_id: None,
            child_conversation: None,
            background: Some(true),
            started_at: Some(started.into()),
            ended_at: ended.map(str::to_owned),
            duration_ms: ended.map(|_| 1),
            progress: None,
            summary: None,
            output: None,
            last_event: None,
        }
    }

    /// The process's end rules over one list: work with no end begun before
    /// the process started is `interrupted` with no end time (a resumed
    /// agent's current run began after it); a finished task keeps its end;
    /// the word that no shell runs ends only shells begun before it; with
    /// nothing known every task is as recorded.
    #[test]
    fn the_end_rules_over_a_list() {
        use TaskKind::{BackgroundAgent as A, BackgroundShell as S};
        use TaskState::*;
        let mut facts = yahui_agents::projection::Facts::default();
        for t in [
            bare("a-resumed", A, Running, "2026-01-01T00:10:00Z", None),
            bare("b-old-shell", S, Running, "2026-01-01T00:01:00Z", None),
            bare("c-old-agent", A, WaitingBackground, "2026-01-01T00:01:00Z", None),
            bare("d-done", A, Completed, "2026-01-01T00:01:00Z", Some("2026-01-01T00:02:00Z")),
            bare("e-late-shell", S, Running, "2026-01-01T00:12:00Z", None),
        ] {
            facts.tasks.insert(t.id.as_str().to_owned(), t);
        }
        let states = |p: ProcessTimes| ChildWork::default().tasks(&facts, &[], p).into_iter().map(|t| (t.state, t.ended_at, t.duration_ms)).collect::<Vec<_>>();
        let done = (Completed, Some("2026-01-01T00:02:00Z".to_owned()), Some(1));
        assert_eq!(
            states(ProcessTimes { started_at: Some(at("2026-01-01T00:05:00Z")), no_shell_since: None }),
            [(Running, None, None), (Interrupted, None, None), (Interrupted, None, None), done.clone(), (Running, None, None)]
        );
        assert_eq!(
            states(ProcessTimes::default()),
            [(Running, None, None), (Running, None, None), (WaitingBackground, None, None), done.clone(), (Running, None, None)]
        );
        assert_eq!(
            states(ProcessTimes { started_at: None, no_shell_since: Some(at("2026-01-01T00:11:00Z")) }),
            [(Running, None, None), (Interrupted, None, None), (WaitingBackground, None, None), done, (Running, None, None)]
        );
    }

    /// A sub-agent's records are opened only for an agent whose child
    /// records carry what the parent's do not (Claude Code's); an unfinished
    /// child of any other agent opens none. Before: every agent's unfinished
    /// child kept a reader of its records open.
    #[test]
    fn only_an_agent_whose_child_records_carry_work_opens_them() {
        let dir = tempfile::tempdir().unwrap();
        let mut facts = yahui_agents::projection::Facts::default();
        facts.tasks.insert("toolu_agent".into(), bare("toolu_agent", TaskKind::BackgroundAgent, TaskState::Running, "2026-01-01T00:00:00Z", None));
        let child = Child { key: "ag-1".into(), path: dir.path().join("agent-ag-1.jsonl"), launched_by: None, task_id: Some(TaskId::from("toolu_agent")), interim_at: None, ended_at: None };
        for def in agents::AGENTS {
            let mut work = ChildWork::default();
            work.open(def, &facts.tasks, std::slice::from_ref(&child), ProcessTimes::default());
            assert_eq!(work.open.contains_key("ag-1"), def.kind == yahui_agents::claude::KIND, "{}", def.kind);
        }
    }

    /// The published terminal while the agent's own status and its record
    /// agree that the main session works: working, derived, over idle or
    /// done, and Stop goes by it; otherwise, or while the backend already
    /// says working or blocked, the backend's word stands.
    #[test]
    fn the_running_main_turn_publishes_the_terminal_working() {
        let status = |state: &str| TerminalStatus { state: state.into(), reason: Some("backend".into()), source: StatusSource::ProgramReported, observed_at: "2026-01-01T00:00:00Z".into(), extra: Default::default() };
        for st in ["idle", "done"] {
            let mut s = status(st);
            publish_turn(&mut s, true);
            assert_eq!((s.state.as_str(), s.reason.as_deref(), s.source.clone()), ("working", None, StatusSource::Derived), "{st}");
            assert_eq!(input_status(&s, false), "working");
            assert_eq!(admit_key_by_status(Some(input_status(&s, false)), false).ok(), Some(()));
        }
        for (st, runs) in [("idle", false), ("working", true), ("blocked", true)] {
            let mut s = status(st);
            publish_turn(&mut s, runs);
            assert_eq!((s.state.as_str(), s.source.clone()), (st, StatusSource::ProgramReported));
        }
    }

    /// The main session idle while its sub-agents wait: Send is offered,
    /// Stop (and steer, take-back) not, whatever the tasks do.
    #[test]
    fn main_idle_with_waiting_sub_agents_offers_send_not_stop() {
        let c = Conv {
            agent: agents::find("claude").expect("claude"),
            session_id: "s1".into(),
            path: None,
            parent: None,
            terminal: Some("term-1".into()),
            binding: Some(BindingToken::from("bt_1")),
            reader: None,
            turn_runs: false,
            signed_out: false,
        };
        let rt = RuntimeView {
            runtime_id: "rt-1".into(),
            session: "main".into(),
            epoch: "e1".into(),
            live: true,
            capabilities: vec![AGENT_INPUT_CAPABILITY.into()],
            reverse: Default::default(),
        };
        let caps = AgentService::capabilities_of(&c, Some(&terminal("idle")), Some(&rt), None, None, None, false, false, None);
        assert!(caps.allows(PROMPT_SUBMIT), "{caps:?}");
        for k in [AGENT_INTERRUPT, AGENT_STEER, AGENT_EDIT_QUEUED] {
            assert_eq!(caps.unavailable.get(k), Some(&UnavailableReason::NotWorking), "{k}: {caps:?}");
        }
    }

    /// A turn that fails on a usage limit resetting `resets` (Unix s), at
    /// `t(1)`, then Claude Code's note at `t(2)` that it will go on by itself
    /// at clock time `clock`; `t(s)`: a time `s` seconds after the turn began.
    pub(super) fn limited(t: &dyn Fn(i64) -> String, resets: i64, clock: Option<&str>) -> Vec<Value> {
        let info = json!({"status": "rejected", "resetsAt": resets, "rateLimitType": "invented_window"});
        let mut recs = vec![
            prompt("u1", &t(0), "go"),
            rec("x1", &t(1), false, json!({"type": "assistant", "isApiErrorMessage": true, "error": "rate_limit", "apiError": "usage_limit_reached",
                "apiErrorParams": {"rate_limit_info": info}, "quotaLimits": info,
                "message": {"id": "x1", "model": "<synthetic>", "role": "assistant", "stop_reason": "stop_sequence", "content": [{"type": "text", "text": "You've hit an invented limit · resets later"}]}})),
        ];
        if let Some(c) = clock {
            recs.push(rec("i1", &t(2), false, json!({"type": "system", "subtype": "informational", "level": "notice", "content": format!("Usage limit reached · set to continue automatically at {c}")})));
        }
        recs
    }

    /// A wait the record set before the bound process started is not that
    /// process's: the limit has no wait state then (`unknown`, no continue
    /// time) and ends at its reset by the clock with no new record, while
    /// for the process that set it (or with no start known) the wait stands,
    /// also past the reset. Before: the wait stood whatever process was
    /// bound.
    #[test]
    fn a_wait_set_before_the_bound_process_started_is_not_its_own() {
        let now = yahui_agents::codex::clock::unix_ms() / 1000;
        let t = |s: i64| agents::rfc3339_from_unix(now - 3600 + s);
        let (_dir, parent, _child) = files();
        append(&parent, &limited(&t, now + 3600, Some("4:30pm")));
        let mut r = reader(&parent);
        let before = Some(at(&t(-10)));
        let after = Some(at(&t(100)));
        let wait = |l: &LiveState| l.limit.as_ref().map(|l| (l.auto_continue.clone(), l.continues_at.is_some(), l.resets_at.is_some()));
        let set = Some((Some(AutoContinue::Scheduled), true, true));
        assert_eq!(wait(&live(&mut r, before)), set, "the process that set it");
        assert_eq!(wait(&live(&mut r, None)), set, "no start known");
        assert_eq!(wait(&live(&mut r, after)), Some((Some(AutoContinue::Indeterminate), false, true)), "a process started after it");
        // Past the reset, with no new record.
        yahui_agents::codex::clock::advance(std::time::Duration::from_secs(2 * 3600));
        assert_eq!(wait(&live(&mut r, after)), None, "over at its reset");
        assert_eq!(wait(&live(&mut r, before)), set, "the process that set it still waits");
    }
}

#[cfg(test)]
mod view_tests {
    //! Timeline views through the service (docs/03-agents/03.03 §8.1–§8.3):
    //! the fake backend, no process started, hand-written Claude Code
    //! records (invented text, no session content).
    use super::*;
    use crate::engine::EngineConfig;
    use crate::fake::FakeBackend;
    use crate::ids::IdDeriver;
    use serde_json::{json, Value};
    use std::io::Write as _;

    fn cc(uuid: &str, parent: Option<&str>, extra: Value) -> Value {
        let mut v = json!({"uuid": uuid, "parentUuid": parent, "isSidechain": false, "sessionId": "s1",
            "timestamp": "2026-01-01T00:00:00.000Z", "cwd": "/w", "version": "2.1.0", "userType": "external"});
        for (k, x) in extra.as_object().unwrap() {
            v[k] = x.clone();
        }
        v
    }

    /// A prompt and a Bash call, its result (`done`) and an answer.
    fn turn(n: u32, parent: Option<&str>, done: bool) -> Vec<Value> {
        turn_with(n, parent, done, "invented output")
    }

    /// [`turn`] with the call's output.
    fn turn_with(n: u32, parent: Option<&str>, done: bool, output: &str) -> Vec<Value> {
        let (u, a, r, e) = (format!("u{n}"), format!("a{n}"), format!("r{n}"), format!("e{n}"));
        let mut v = vec![
            cc(&u, parent, json!({"type": "user", "origin": {"kind": "human"}, "message": {"role": "user", "content": format!("prompt {n}")}})),
            cc(&a, Some(&u), json!({"type": "assistant", "message": {"id": format!("m{n}"), "model": "x", "role": "assistant", "stop_reason": "tool_use",
                "content": [{"type": "tool_use", "id": format!("toolu_{n}"), "name": "Bash", "input": {"command": format!("make step{n}")}}]}})),
        ];
        if done {
            v.push(cc(&r, Some(&a), json!({"type": "user", "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": format!("toolu_{n}"), "content": output, "is_error": false}]}})));
            v.push(cc(&e, Some(&r), json!({"type": "assistant", "message": {"id": format!("n{n}"), "model": "x", "role": "assistant", "stop_reason": "end_turn", "content": [{"type": "text", "text": format!("answer {n}")}]}})));
        }
        v
    }

    fn write(path: &std::path::Path, recs: &[Value]) {
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(path).unwrap();
        for r in recs {
            writeln!(f, "{r}").unwrap();
        }
    }

    async fn service(dir: &std::path::Path, max_readers: usize) -> Arc<AgentService> {
        let fb = Arc::new(FakeBackend::open(None).unwrap());
        let backend: Arc<dyn Backend> = fb;
        let engine = Engine::new(
            Arc::new(IdDeriver::new(&[3; 32], MachineId::from("m_t"))),
            backend,
            "c_test".into(),
            EngineConfig { min_refresh_interval: Duration::ZERO, watch_queue_bytes: 1 << 20, home: Some(dir.to_string_lossy().into_owned()) },
        );
        AgentService::new(engine, AgentConfig { env: Some(Env::from_home(dir)), max_readers, ..AgentConfig::default() })
    }

    /// A conversation read from a record file of its own, with `recs`.
    fn conversation(svc: &AgentService, dir: &std::path::Path, id: &str, recs: &[Value]) -> std::path::PathBuf {
        let path = dir.join(format!("{id}.jsonl"));
        write(&path, recs);
        let c = Conv { agent: agents::find("claude").unwrap(), session_id: id.into(), path: Some(path.clone()), parent: None, terminal: None, binding: None, reader: None, turn_runs: false, signed_out: false };
        svc.inner.lock().unwrap().convs.insert(ConversationId::from(id), c);
        path
    }

    fn params(id: &str, extra: Value) -> AgentWatchParams {
        let mut v = json!({"machine_id": "m_t", "conversation_id": id});
        for (k, x) in extra.as_object().unwrap() {
            v[k] = x.clone();
        }
        serde_json::from_value(v).unwrap()
    }

    async fn watch(svc: &Arc<AgentService>, id: &str, extra: Value) -> Result<(AgentWatchResult, Arc<WatchQueue>), ApiError> {
        svc.watch(params(id, extra), Arc::new(Notify::new()), false).await
    }

    fn events(q: &WatchQueue) -> Vec<(&'static str, Value)> {
        q.activate();
        let mut out = Vec::new();
        while let (Some(e), _) = q.pop() {
            out.push((e.r#type, serde_json::from_str(e.data.get()).unwrap()));
        }
        out
    }

    fn kinds(items: &[Item]) -> Vec<(&'static str, bool)> {
        items.iter().map(|i| (i.kind(), i.head)).collect()
    }

    fn patch_kinds(v: &Value) -> Vec<(String, bool)> {
        v["items"].as_array().unwrap().iter().map(|i| (i["kind"].as_str().unwrap().to_owned(), i["head"].as_bool().unwrap_or(false))).collect()
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_surface_watch_carries_runs_while_a_full_watch_carries_every_item() {
        let dir = tempfile::tempdir().unwrap();
        let svc = service(dir.path(), 8).await;
        let mut recs = turn(1, None, true);
        recs.extend(turn(2, Some("e1"), true));
        let path = conversation(&svc, dir.path(), "c_1", &recs);

        let (surface, sq) = watch(&svc, "c_1", json!({"view": "surface"})).await.unwrap();
        let s = &surface.snapshot;
        assert_eq!(
            kinds(&s.items),
            [("user_message", false), ("work", false), ("assistant_message", false), ("user_message", false), ("work", false), ("assistant_message", false)]
        );
        let ItemBody::Work(w) = &s.items[1].body else { panic!() };
        assert_eq!((w.tool_calls, s.items[1].id.as_str()), (1, "w:t:toolu_1"));
        let (full, fq) = watch(&svc, "c_1", json!({})).await.unwrap();
        assert_eq!(full.snapshot.items.iter().filter(|i| i.kind() == "tool_call").count(), 2);
        assert!(full.snapshot.items.iter().all(|i| !i.head));

        // A new turn starts a call: the surface watch gets its run and the
        // running call as a head, the full watch the call whole.
        write(&path, &turn(3, Some("e2"), false));
        svc.poll_tick().await;
        let (ty, p) = events(&sq).pop().unwrap();
        assert_eq!(ty, AGENT_PATCH);
        assert_eq!(patch_kinds(&p), [("user_message".into(), false), ("work".into(), false), ("tool_call".into(), true)]);
        assert!(p["items"][2].get("input").is_none());
        let (_, p) = events(&fq).pop().unwrap();
        assert_eq!(patch_kinds(&p), [("user_message".into(), false), ("tool_call".into(), false)]);
        assert!(p["items"][1].get("input").is_some());

        // A page of one entry, and the page before it as history continues it.
        let (one, _) = watch(&svc, "c_1", json!({"view": "surface", "limit": 1})).await.unwrap();
        assert_eq!(kinds(&one.snapshot.items), [("work", false), ("tool_call", true)]);
        assert!(one.snapshot.page.has_more);
        let generation = one.snapshot.conversation.generation.clone();
        let h = svc
            .history(serde_json::from_value(json!({"machine_id": "m_t", "conversation_id": "c_1", "generation": generation, "before": one.snapshot.page.before, "limit": 2, "view": "surface"})).unwrap())
            .await
            .unwrap();
        assert_eq!(kinds(&h.items), [("assistant_message", false), ("user_message", false)]);

        // A fold opens: its run's members as heads; a row opens: its whole item.
        let items = |v: Value| {
            let mut p = json!({"machine_id": "m_t", "conversation_id": "c_1", "generation": generation});
            for (k, x) in v.as_object().unwrap() {
                p[k] = x.clone();
            }
            svc.items(serde_json::from_value(p).unwrap())
        };
        let r = items(json!({"runs": ["w:t:toolu_1"], "head": true})).await.unwrap();
        assert_eq!(kinds(&r.items), [("tool_call", true)]);
        assert!(!r.page.has_more);
        let r = items(json!({"ids": ["t:toolu_1", "not-there"]})).await.unwrap();
        assert_eq!(kinds(&r.items), [("tool_call", false)]);
        assert!(matches!(&r.items[0].body, ItemBody::ToolCall(t) if t.input.is_some()));
        assert!(!r.page.has_more);
        let stale = items(json!({"ids": ["t:toolu_1"], "generation": "other.0"})).await.unwrap_err();
        assert_eq!(stale.code, ApiErrorCode::ResyncRequired);
    }

    /// A surface watch opened before the conversation's first record (its
    /// file not found yet) gets what is read once the file appears in the
    /// surface view: runs, and the running call as a head without its input
    /// and output. The full watch beside it gets every item whole.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_surface_watch_opened_before_the_first_record_gets_the_surface_view() {
        let dir = tempfile::tempdir().unwrap();
        let svc = service(dir.path(), 8).await;
        // Known by its session only: the record is looked for under the home.
        let c = Conv { agent: agents::find("claude").unwrap(), session_id: "c_1".into(), path: None, parent: None, terminal: None, binding: None, reader: None, turn_runs: false, signed_out: false };
        svc.inner.lock().unwrap().convs.insert(ConversationId::from("c_1"), c);
        let (surface, sq) = watch(&svc, "c_1", json!({"view": "surface"})).await.unwrap();
        assert!(surface.snapshot.items.is_empty());
        assert_eq!(surface.snapshot.page.index_state, IndexState::Building);
        let (_, fq) = watch(&svc, "c_1", json!({})).await.unwrap();

        let projects = dir.path().join(".claude/projects/-w");
        std::fs::create_dir_all(&projects).unwrap();
        let mut recs = turn(1, None, true);
        recs.extend(turn(2, Some("e1"), false));
        write(&projects.join("c_1.jsonl"), &recs);
        svc.poll_tick().await;
        let (ty, p) = events(&sq).pop().unwrap();
        assert_eq!(ty, AGENT_PATCH);
        assert_eq!(
            patch_kinds(&p),
            [
                ("user_message".into(), false),
                ("work".into(), false),
                ("assistant_message".into(), false),
                ("user_message".into(), false),
                ("work".into(), false),
                ("tool_call".into(), true),
            ]
        );
        assert!(p["items"][5].get("input").is_none() && p["items"][5].get("output").is_none());
        let (_, p) = events(&fq).pop().unwrap();
        assert_eq!(
            patch_kinds(&p),
            [
                ("user_message".into(), false),
                ("tool_call".into(), false),
                ("assistant_message".into(), false),
                ("user_message".into(), false),
                ("tool_call".into(), false),
            ]
        );
        assert!(p["items"][1].get("input").is_some() && p["items"][1].get("output").is_some());
    }

    /// A reset found when another watch opens ends the watches open before
    /// it, as every reset does: none gets the new generation's patches (a
    /// surface watch would get them in the full view).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_reset_found_by_a_new_watch_ends_the_watches_open_before_it() {
        let dir = tempfile::tempdir().unwrap();
        let svc = service(dir.path(), 8).await;
        let path = conversation(&svc, dir.path(), "c_1", &turn(1, None, true));
        let (_, sq) = watch(&svc, "c_1", json!({"view": "surface"})).await.unwrap();
        assert!(events(&sq).is_empty());
        // The record is cut back: the reader starts a new generation.
        std::fs::write(&path, "").unwrap();
        let (_, fq) = watch(&svc, "c_1", json!({})).await.unwrap();
        write(&path, &turn(2, None, false));
        svc.poll_tick().await;
        let got: Vec<(&str, Option<String>)> = events(&sq).into_iter().map(|(ty, v)| (ty, v["reason"].as_str().map(str::to_owned))).collect();
        assert_eq!(got, [(AGENT_RESET, Some("file_truncated".to_owned())), (yahui_protocol::catalog::event_type::WATCH_CLOSED, Some("conversation_reset".to_owned()))]);
        assert!(sq.is_closed());
        // The new watch reads on.
        let (ty, p) = events(&fq).pop().unwrap();
        assert_eq!(ty, AGENT_PATCH);
        assert_eq!(patch_kinds(&p), [("user_message".into(), false), ("tool_call".into(), false)]);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_ids_read_past_the_page_budget_says_so_and_continues_before_its_cursor() {
        let dir = tempfile::tempdir().unwrap();
        let svc = service(dir.path(), 8).await;
        // Six calls, each with an output of 30,000 bytes (inline: under
        // 32 KiB): together past the 128 KiB a page holds.
        let output = "x".repeat(30_000);
        let mut recs = Vec::new();
        for n in 1..=6 {
            let parent = (n > 1).then(|| format!("e{}", n - 1));
            recs.extend(turn_with(n, parent.as_deref(), true, &output));
        }
        conversation(&svc, dir.path(), "c_1", &recs);
        let (w, _q) = watch(&svc, "c_1", json!({"view": "surface"})).await.unwrap();
        let generation = w.snapshot.conversation.generation.clone();
        let ids: Vec<String> = (1..=6).map(|n| format!("t:toolu_{n}")).collect();
        let read = |before: Option<HistoryCursor>| {
            let p = json!({"machine_id": "m_t", "conversation_id": "c_1", "generation": generation, "ids": ids, "before": before});
            svc.items(serde_json::from_value(p).unwrap())
        };
        // The newest ids first, up to the budget; the page says more is there.
        let first = read(None).await.unwrap();
        let got: Vec<&str> = first.items.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(got, ["t:toolu_3", "t:toolu_4", "t:toolu_5", "t:toolu_6"]);
        assert!(first.page.has_more);
        // The same ids before its cursor: the rest, and nothing more.
        let rest = read(first.page.before.clone()).await.unwrap();
        let got: Vec<&str> = rest.items.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(got, ["t:toolu_1", "t:toolu_2"]);
        assert!(!rest.page.has_more && rest.page.before.is_none());
        assert!(rest.items.iter().all(|i| matches!(&i.body, ItemBody::ToolCall(t) if t.output.is_some())));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_preload_never_releases_a_reader_and_gives_way_to_a_watch() {
        let dir = tempfile::tempdir().unwrap();
        let svc = service(dir.path(), 1).await;
        for id in ["c_a", "c_b"] {
            conversation(&svc, dir.path(), id, &turn(1, None, true));
        }
        let (_, preload) = watch(&svc, "c_a", json!({"view": "surface", "limit": 20, "preload": true})).await.unwrap();
        // Another preload does not take the only reader.
        let refused = watch(&svc, "c_b", json!({"view": "surface", "preload": true})).await.unwrap_err();
        assert_eq!(refused.code, ApiErrorCode::ResourceLimit);
        assert!(!preload.is_closed());
        // A watch without preload does: the preload ends, reason `evicted`.
        watch(&svc, "c_b", json!({"view": "surface"})).await.unwrap();
        assert!(preload.is_closed());
        let (ty, v) = events(&preload).pop().unwrap();
        assert_eq!((ty, v["reason"].as_str()), (yahui_protocol::catalog::event_type::WATCH_CLOSED, Some("evicted")));
        // Now nothing gives way: a watch is refused rather than ending one.
        let refused = watch(&svc, "c_a", json!({"view": "surface"})).await.unwrap_err();
        assert_eq!(refused.code, ApiErrorCode::ResourceLimit);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_reader_started_again_starts_a_new_generation() {
        let dir = tempfile::tempdir().unwrap();
        let svc = service(dir.path(), 8).await;
        conversation(&svc, dir.path(), "c_1", &turn(1, None, true));
        let (first, q) = watch(&svc, "c_1", json!({})).await.unwrap();
        q.cancel();
        // The reader is released (as after `idle_reader` without watches).
        svc.inner.lock().unwrap().convs.get_mut(&ConversationId::from("c_1")).unwrap().reader = None;
        let (second, _) = watch(&svc, "c_1", json!({})).await.unwrap();
        // The new reader restarts its revisions: under a new generation.
        assert_ne!(first.snapshot.conversation.generation, second.snapshot.conversation.generation);
        assert!(second.snapshot.conversation.generation.starts_with(&gen_base(&ConversationId::from("c_1"))));
    }
}
