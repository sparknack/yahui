//! The recording format (`data/recordings/*.json`, see
//! `data/README.md`).
//!
//! A recording is one agent's conversation as the agent itself would leave
//! it: the **timeline** is the recorded path, a list of points in the order
//! the agent wrote them; each point appends records to the agent's session
//! files (or rows to opencode's database) and may change the terminal's
//! screen and status. A point can **wait** for the user (a question, a
//! permission prompt): playback stops there. **Rules** say how the agent
//! reacts to what arrives in its terminal while a point is the current one
//! (the keys and text the adapter typed for a UI action): they play
//! off-path **nodes** (the agent's reaction on another branch), then go on
//! with the recording, stay where they are, or jump to a later point.
//! Off-path nodes may have rules of their own, so a scenario can go several
//! rounds (question → answer → follow-up question → answer → result).

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Recording {
    /// Unique among recordings (`claude`, `claude-trust`, …).
    pub id: String,
    /// The agent kind as the backend names it (`claude`, `codex`, `pi`,
    /// `omp`, `opencode`, `agy`): the fake terminal's agent and the agent
    /// its integration reports.
    pub agent: String,
    /// What the menu shows.
    pub name: String,
    #[serde(default)]
    pub about: String,
    /// Where the shapes come from (versions, observations, fixtures).
    #[serde(default)]
    pub shapes: String,
    pub terminal: TerminalSpec,
    /// The files the agent writes, by name (`main` is the session file).
    #[serde(default)]
    pub files: BTreeMap<String, FileSpec>,
    /// opencode's database.
    #[serde(default)]
    pub db: Option<DbSpec>,
    /// Screens by name: the terminal's visible screen as the agent draws it
    /// (plain text, or ANSI when it holds escapes). Bundled from fixture
    /// files at build time.
    #[serde(default)]
    pub screens: BTreeMap<String, String>,
    /// The time of the first record (`YYYY-MM-DDTHH:MM:SS[.fff]Z`).
    pub start: String,
    /// The terminal before the first point.
    pub initial: Initial,
    /// The recorded path.
    pub timeline: Vec<Node>,
    /// Off-path nodes, played by rules.
    #[serde(default)]
    pub nodes: BTreeMap<String, Node>,
    /// Played (with `{{text}}` set) when a prompt arrives that no rule of the
    /// current point takes and no dialog is shown: the agent answers an
    /// unscripted message so the user can always type something.
    #[serde(default)]
    pub unscripted: Vec<String>,
    /// Interaction paths the tests walk through the real adapter (see
    /// `tests/recordings.rs`).
    #[serde(default)]
    pub paths: Vec<PathSpec>,
}

/// A walk through an interactive part: UI actions, each typed into the
/// player the way the adapter types it, and what must follow.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PathSpec {
    pub name: String,
    /// The point the walk starts after.
    pub from: String,
    /// The walk leaves the scripted path on purpose (wrong or unexpected
    /// input).
    #[serde(default)]
    pub off: bool,
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Step {
    #[serde(rename = "do")]
    pub action: Action,
    /// The player's reaction to the (last) input: `moved`, `rule`,
    /// `unscripted`, `ignored`.
    #[serde(default)]
    pub reaction: Option<String>,
    /// The last applied node once the played nodes are done.
    #[serde(default)]
    pub at: Option<String>,
    #[serde(default)]
    pub waiting: Option<bool>,
    /// What the agent's screen reader reads afterwards (`dialog`,
    /// `input_empty`, …: `ScreenState::word`).
    #[serde(default)]
    pub screen: Option<String>,
    /// Text the conversation shows afterwards (the reader's items).
    #[serde(default)]
    pub shows: Vec<String>,
}

/// A UI action, typed as the adapter types it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    /// Answer the dialog on screen with option `n` (0-based): the arrow
    /// keys the adapter computes from the screen, then Enter.
    Answer(usize),
    /// Answer a question form in one action (`answer_by: questions`), one
    /// answer per question in order: the keys the adapter's walk gives, each
    /// screen read and checked before the next. Where the walk stops (a
    /// screen it does not expect), nothing more is typed.
    Answers(Vec<Pick>),
    /// Send a message (paste and the agent's submit key).
    Send(String),
    /// Paste without submitting.
    Paste(String),
    /// One key.
    Key(String),
    /// Stop the turn (the agent's stop key, as often as it takes).
    Stop,
    /// Let the recording play on until it waits or ends.
    Run,
}

/// One question's answer in [`Action::Answers`]: option `n` (0-based), or
/// `{"options": [0, 2], "text": "…"}` (several options, typed text).
#[derive(Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Pick {
    One(usize),
    Many {
        #[serde(default)]
        options: Vec<usize>,
        #[serde(default)]
        text: Option<String>,
    },
}

/// As the paths write it (`1`, `{options: [0, 2], text: "…"}`).
impl std::fmt::Debug for Pick {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Pick::One(n) => write!(f, "{n}"),
            Pick::Many { options, text: None } => write!(f, "{{options: {options:?}}}"),
            Pick::Many { options, text: Some(t) } => write!(f, "{{options: {options:?}, text: {t:?}}}"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TerminalSpec {
    pub argv: Vec<String>,
    pub title: String,
    /// The terminal's working directory, relative to the test home.
    pub cwd: String,
    /// The session the agent's integration reports to the backend.
    pub report: Report,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Report {
    /// The path of a declared file (`main`).
    File(String),
    /// A session id (opencode).
    Id(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Initial {
    #[serde(default)]
    pub screen: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileSpec {
    /// Relative to the test home.
    pub path: String,
    /// Fields every JSON record written to this file starts from (the
    /// record's own fields win).
    #[serde(default)]
    pub base: Map<String, Value>,
    /// Parent links: a record with the `id` field and without the `parent`
    /// field gets the previous record's id (null for the first).
    #[serde(default)]
    pub chain: Option<Chain>,
    /// A record without this field gets the recording's clock; a record's
    /// own value moves with the clock like `times`.
    #[serde(default)]
    pub clock: Option<ClockField>,
    /// Times the records hold (JSON pointers: epoch seconds, epoch
    /// milliseconds or RFC 3339, as written). When the recording plays now
    /// (the live clock) they move with its clock.
    #[serde(default)]
    pub times: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Chain {
    pub id: String,
    pub parent: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClockField {
    pub field: String,
    /// `iso_ms` (default), `iso`, `epoch_ms`, `epoch_s`.
    #[serde(default)]
    pub format: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DbSpec {
    /// Relative to the test home.
    pub path: String,
    /// The tables as the agent creates them.
    pub schema: String,
    /// The session the rows belong to.
    pub session: String,
    /// Times the rows hold (JSON pointers into the `sql` operations, as
    /// `FileSpec::times`): they move with the clock in the same way.
    #[serde(default)]
    pub times: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Node {
    pub id: String,
    /// The message type this point shows (the timeline's label).
    #[serde(default)]
    pub kind: String,
    /// Matrix cells this point demonstrates (`claude-12`).
    #[serde(default)]
    pub covers: Vec<String>,
    /// Earlier points this one depends on (its prerequisites).
    #[serde(default)]
    pub needs: Vec<String>,
    /// The recorded pause before this point, at 1× speed.
    #[serde(default)]
    pub gap_ms: Option<u64>,
    /// Records for the `main` file.
    #[serde(default)]
    pub records: Vec<Value>,
    /// Records for other files.
    #[serde(default)]
    pub write: Vec<Write>,
    /// opencode rows (see [`crate::sink::FsSink::sql`]).
    #[serde(default)]
    pub sql: Vec<Value>,
    #[serde(default)]
    pub screen: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    /// The terminal's title (what the agent sets with OSC 0/2).
    #[serde(default)]
    pub title: Option<String>,
    /// A dialog on the screen: arrow keys move its selection.
    #[serde(default)]
    pub dialog: Option<DialogSpec>,
    /// Playback stops here until the user acts (or steps on).
    #[serde(default)]
    pub wait: bool,
    /// What the user is expected to do here.
    #[serde(default)]
    pub hint: Option<String>,
    #[serde(default)]
    pub on: Vec<Rule>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Write {
    pub file: String,
    pub records: Vec<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DialogSpec {
    /// One screen per option: the screen with that option selected.
    pub screens: Vec<String>,
    #[serde(default)]
    pub selected: usize,
    /// The selection moves with ←/→ instead of ↑/↓.
    #[serde(default)]
    pub horizontal: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Rule {
    #[serde(rename = "match")]
    pub when: Match,
    /// Off-path nodes to play, in order.
    #[serde(default)]
    pub play: Vec<String>,
    /// `continue` (default): the recording goes on after the current point;
    /// `stay`: back at this point once the nodes are played (its screen and
    /// rules again); a later timeline point's id: the recording goes on from
    /// that point (the points in between are skipped).
    #[serde(default)]
    pub then: Option<String>,
    /// What this branch is (shown in the window, used in reports).
    #[serde(default)]
    pub note: Option<String>,
}

/// What an input must be. All given fields must match.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Match {
    /// Enter on the dialog's option with this index (0-based).
    #[serde(default)]
    pub answer: Option<usize>,
    /// A key by its logical name (`esc`, `ctrl+enter`, `alt+m`, `up`).
    #[serde(default)]
    pub key: Option<String>,
    /// With `key`: pressed while the dialog's screen with this index
    /// (0-based) shows (Space ticks the option under the cursor).
    #[serde(default)]
    pub selected: Option<usize>,
    /// A submitted prompt with exactly this text (trimmed), `*` for any.
    #[serde(default)]
    pub prompt: Option<String>,
    /// A submitted prompt containing this text (case-insensitive).
    #[serde(default)]
    pub contains: Option<String>,
    /// Anything that arrives.
    #[serde(default)]
    pub any: bool,
}

impl Match {
    /// A short description (`answer 2`, `key esc`, `any prompt`).
    pub fn describe(&self) -> String {
        if let Some(a) = self.answer {
            return format!("answer {}", a + 1);
        }
        if let (Some(k), Some(i)) = (&self.key, self.selected) {
            return format!("key {k} on {}", i + 1);
        }
        if let Some(k) = &self.key {
            return format!("key {k}");
        }
        match (&self.prompt, &self.contains) {
            (Some(p), _) if p == "*" => "any prompt".into(),
            (Some(p), _) => format!("prompt \"{p}\""),
            (None, Some(c)) => format!("prompt containing \"{c}\""),
            _ if self.any => "anything".into(),
            _ => "nothing".into(),
        }
    }
}

impl Recording {
    /// A timeline point's index.
    pub fn index_of(&self, id: &str) -> Option<usize> {
        self.timeline.iter().position(|n| n.id == id)
    }

    /// A node by id: a timeline point or an off-path node.
    pub fn node(&self, id: &str) -> Option<&Node> {
        self.timeline.iter().find(|n| n.id == id).or_else(|| self.nodes.get(id))
    }

    /// The first timeline point that covers a matrix cell.
    pub fn first_covering(&self, cell: &str) -> Option<usize> {
        self.timeline.iter().position(|n| n.covers.iter().any(|c| c == cell))
    }

    /// Every matrix cell some point covers (timeline or off-path).
    pub fn covered(&self) -> BTreeSet<String> {
        self.timeline.iter().chain(self.nodes.values()).flat_map(|n| n.covers.iter().cloned()).collect()
    }

    /// Structural checks: ids unique, every reference resolves, prerequisites
    /// come earlier, off-path node keys match their ids.
    pub fn check(&self) -> Result<(), String> {
        let err = |m: String| Err(format!("recording {}: {m}", self.id));
        let mut ids = BTreeSet::new();
        for n in &self.timeline {
            if !ids.insert(n.id.clone()) {
                return err(format!("duplicate point {}", n.id));
            }
        }
        for (k, n) in &self.nodes {
            if k != &n.id {
                return err(format!("node key {k} has id {}", n.id));
            }
            if !ids.insert(n.id.clone()) {
                return err(format!("node {} is also a point", n.id));
            }
        }
        if !self.files.contains_key("main") && self.db.is_none() {
            return err("no main file and no database".into());
        }
        if let Report::File(f) = &self.terminal.report {
            if !self.files.contains_key(f) {
                return err(format!("report names file {f}"));
            }
        }
        for s in self.initial.screen.iter() {
            if !self.screens.contains_key(s) {
                return err(format!("initial screen {s}"));
            }
        }
        for u in &self.unscripted {
            if !self.nodes.contains_key(u) {
                return err(format!("unscripted node {u}"));
            }
        }
        for (name, f) in &self.files {
            if let Some(t) = f.times.iter().find(|t| !t.starts_with('/')) {
                return err(format!("file {name}: time {t} is not a JSON pointer"));
            }
        }
        if let Some(t) = self.db.iter().flat_map(|d| &d.times).find(|t| !t.starts_with('/')) {
            return err(format!("db: time {t} is not a JSON pointer"));
        }
        for (i, n) in self.timeline.iter().enumerate() {
            for need in &n.needs {
                match self.index_of(need) {
                    Some(j) if j < i => {}
                    _ => return err(format!("{}: needs {need}, which is not an earlier point", n.id)),
                }
            }
        }
        for p in &self.paths {
            if self.index_of(&p.from).is_none() {
                return err(format!("path {}: from {} is not a point", p.name, p.from));
            }
            for st in &p.steps {
                if let Some(a) = &st.at {
                    if self.node(a).is_none() {
                        return err(format!("path {}: at {a} is not a node", p.name));
                    }
                }
            }
        }
        for n in self.timeline.iter().chain(self.nodes.values()) {
            let at = |m: String| err(format!("{}: {m}", n.id));
            for s in n.screen.iter().chain(n.dialog.iter().flat_map(|d| d.screens.iter())) {
                if !self.screens.contains_key(s) {
                    return at(format!("screen {s} is not declared"));
                }
            }
            if let Some(d) = &n.dialog {
                if d.screens.is_empty() || d.selected >= d.screens.len() {
                    return at("dialog without screens or selection out of range".into());
                }
            }
            if !n.records.is_empty() && !self.files.contains_key("main") {
                return at("records without a main file".into());
            }
            for w in &n.write {
                if !self.files.contains_key(&w.file) {
                    return at(format!("writes undeclared file {}", w.file));
                }
            }
            if !n.sql.is_empty() && self.db.is_none() {
                return at("sql without a database".into());
            }
            for r in &n.on {
                for p in &r.play {
                    if !self.nodes.contains_key(p) {
                        return at(format!("rule plays unknown node {p}"));
                    }
                }
                let here = self.index_of(&n.id);
                match r.then.as_deref() {
                    None | Some("continue") | Some("stay") => {}
                    Some(t) => match (self.index_of(t), here) {
                        (Some(j), Some(i)) if j > i => {}
                        (Some(_), None) => {}
                        _ => return at(format!("rule goes on at {t}, which is not a later point")),
                    },
                }
                if (r.when.answer.is_some() || r.when.selected.is_some()) && n.dialog.is_none() {
                    return at("an answer rule on a point without a dialog".into());
                }
                if r.when.selected.is_some() && r.when.key.is_none() {
                    return at("a rule on a selected option without a key".into());
                }
            }
        }
        Ok(())
    }
}
