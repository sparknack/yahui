//! Playback of one recording.
//!
//! The player keeps a position on the timeline (how many points have been
//! applied) and applies points in order: their records go to the files, their
//! screen and status to the terminal ([`Surface`]). It owns no clock of its
//! own: the host asks [`Player::due`] how long until the next point at the
//! current speed and calls [`Player::advance`] then (or [`Player::step`] for
//! one point now).
//!
//! **Seeking** to point k: when nothing off the recorded path was written and
//! k is ahead, the points up to k are appended; otherwise the files are
//! rebuilt from the first point up to k and put in place as new files (the
//! reader starts over under a new generation, as for `agent.reset`), and the
//! terminal shows what the last of them showed. Replaying to k therefore
//! leaves exactly what playing the first k points once leaves.
//!
//! **Input** (what arrived in the terminal: a prompt, a key) goes to the
//! rules of the current point. A point with a dialog moves its selection on
//! the arrow keys and answers on Enter. A rule plays off-path nodes, then the
//! recording goes on, stays, or jumps ahead. A prompt no rule takes, with no
//! dialog shown, plays the recording's `unscripted` nodes.
//!
//! **Step Back** ([`Player::back`]) is a seek: to the point where the player
//! left the recorded path when it played off-path nodes since (the branch is
//! undone), else to the point before. **Taking a branch**
//! ([`Player::take`]): a seek to after a point, then the input its rule names
//! arrives (the window's timeline offers the rules that play nodes,
//! [`branches`]).

use crate::clock;
use crate::model::{Match, Node, Recording, Rule};
use crate::sink::FsSink;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::Duration;

/// The recorded pause before a point that names none.
pub const DEFAULT_GAP_MS: u64 = 700;
pub const MIN_SPEED: f64 = 0.25;
pub const MAX_SPEED: f64 = 16.0;
const LOG_KEEP: usize = 30;

/// The terminal the agent runs in.
pub trait Surface {
    /// The visible screen (plain text, or ANSI with escapes).
    fn screen(&mut self, frame: &str);
    /// The agent status (`idle`, `working`, `blocked`, `done`).
    fn status(&mut self, state: &str);
    /// The terminal's title.
    fn title(&mut self, _title: &str) {}
}

/// What arrived in the terminal, as the adapter typed it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Input {
    /// Pasted text followed by the submit key.
    Prompt { text: String, key: String },
    /// Pasted text without a submit key (an image path).
    Paste { text: String },
    /// One key by its logical name.
    Key { name: String },
}

impl Input {
    pub fn describe(&self) -> String {
        match self {
            Input::Prompt { text, key } => format!("prompt \"{}\" + {key}", short(text)),
            Input::Paste { text } => format!("paste \"{}\"", short(text)),
            Input::Key { name } => format!("key {name}"),
        }
    }
}

fn short(s: &str) -> String {
    let one = s.replace('\n', "⏎");
    if one.chars().count() > 40 {
        format!("{}…", one.chars().take(40).collect::<String>())
    } else {
        one
    }
}

/// How the player reacted to an input.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "reaction", rename_all = "snake_case")]
pub enum Reaction {
    /// The dialog's selection moved.
    Moved { selected: usize },
    /// A rule of the current point took it.
    Rule { at: String, matched: String, note: Option<String>, played: Vec<String>, then: String },
    /// A prompt nothing took: the unscripted answer.
    Unscripted { played: Vec<String> },
    /// Nothing reacts (the agent would ignore it, or the recording has no
    /// branch for it).
    Ignored { why: String },
}

/// What the window shows of the playback.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct State {
    pub recording: String,
    pub agent: String,
    /// Points applied (0 ..= total).
    pub index: usize,
    pub total: usize,
    /// The last applied node (a point, or an off-path node).
    pub at: Option<String>,
    /// Its message type.
    pub kind: Option<String>,
    pub covers: Vec<String>,
    /// Off-path nodes played since the last point.
    pub branch: Vec<String>,
    pub waiting: bool,
    pub hint: Option<String>,
    /// What the current point reacts to.
    pub expects: Vec<String>,
    /// The dialog's options (screen names) and the selected one.
    pub dialog: Option<(usize, usize)>,
    pub playing: bool,
    pub speed: f64,
    pub generation: u64,
    pub ended: bool,
    pub log: Vec<LogEntry>,
    /// The branch of a timeline point the player took (a rule that played
    /// off-path nodes), until the next point or a seek.
    pub fork: Option<Fork>,
    /// Where Step Back goes ([`Player::back`]); none at the start.
    pub back_to: Option<usize>,
}

/// A rule of a timeline point: `point` is the point's index on the
/// timeline, `rule` the rule's index in its `on`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Fork {
    pub point: usize,
    pub rule: usize,
}

/// A rule of a point that plays off-path nodes (the window draws it as a
/// fork off its timeline).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Branch {
    /// Its index in the point's `on`.
    pub rule: usize,
    pub note: Option<String>,
    /// The input that takes it (`answer 2`, `key esc`, `any prompt`).
    #[serde(rename = "match")]
    pub when: String,
    /// [`Player::take`] can take it: the rule names its input. A rule for
    /// any message (`*`, `any`) waits for the user's own.
    pub takes: bool,
}

/// The rules of `n` that play off-path nodes.
pub fn branches(n: &Node) -> Vec<Branch> {
    n.on.iter()
        .enumerate()
        .filter(|(_, r)| !r.play.is_empty())
        .map(|(i, r)| Branch { rule: i, note: r.note.clone(), when: r.when.describe(), takes: named_input(&r.when, "").is_some() })
        .collect()
}

/// The input a rule names, as the adapter would type it (`submit_key`: the
/// agent's), and the dialog option an answer is on; none when the rule takes
/// any message.
fn named_input(m: &Match, submit_key: &str) -> Option<(Input, Option<usize>)> {
    if let Some(a) = m.answer {
        return Some((Input::Key { name: "enter".into() }, Some(a)));
    }
    if let Some(k) = &m.key {
        return Some((Input::Key { name: k.clone() }, m.selected));
    }
    let text = match (&m.prompt, &m.contains) {
        (Some(p), _) if p != "*" => p.clone(),
        (_, Some(c)) => c.clone(),
        _ => return None,
    };
    Some((Input::Prompt { text, key: submit_key.to_owned() }, None))
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LogEntry {
    pub at: String,
    pub input: String,
    pub reaction: String,
}

/// Values a node's records are filled with: `{{text}}` (the message
/// that arrived), `{{n}}` (how many messages arrived so far, for ids that
/// must not repeat), `{{answer}}` (the chosen option, 1-based).
#[derive(Debug, Clone, Default)]
struct Fill {
    text: String,
    n: u64,
    answer: Option<usize>,
}

/// What happens once the played nodes are done.
#[derive(Debug, Clone, PartialEq)]
enum After {
    Nothing,
    Continue,
    Stay(String),
    Goto(usize),
}

pub struct Player {
    rec: Arc<Recording>,
    fs: FsSink,
    pos: usize,
    /// The node whose rules apply.
    ctx: Option<String>,
    /// The last applied node.
    last: Option<String>,
    sel: usize,
    waiting: bool,
    pending: VecDeque<(String, Fill)>,
    after: After,
    branch: Vec<String>,
    /// The position where the player played off-path nodes since the last
    /// point (Step Back goes there).
    left_at: Option<usize>,
    /// The branch of a timeline point it took since the last point.
    fork: Option<Fork>,
    /// Something off the recorded path was written since the last rebuild.
    diverged: bool,
    playing: bool,
    speed: f64,
    generation: u64,
    /// The time written into records.
    clock_ms: i64,
    /// The recording's own clock at the same point (`clock_ms` as recorded).
    rec_ms: i64,
    /// The recording plays now (the Test Run window): the point sought
    /// lands at the wall clock and every node played is stamped no earlier
    /// than it (the source compares a sent message with the record that
    /// shows it; readers judge reset times against it). The times the
    /// records hold (`FileSpec::times`) move by as much.
    live_clock: bool,
    chains: HashMap<String, Value>,
    counter: u64,
    log: VecDeque<LogEntry>,
    version: u64,
}

fn gap(n: &Node) -> u64 {
    n.gap_ms.unwrap_or(DEFAULT_GAP_MS)
}

fn fill_str(s: &str, f: &Fill, text: &str) -> String {
    let mut s = s.replace("{{text}}", text).replace("{{n}}", &f.n.to_string());
    if let Some(a) = f.answer {
        s = s.replace("{{answer}}", &(a + 1).to_string());
    }
    s
}

/// Fills a record: in JSON values `{{text}}` as is; a string that is
/// exactly `{{n:int}}` becomes the number. A raw line (a record given as a
/// string) is JSON text, so the message is escaped in it.
fn fill_record(v: &Value, f: &Fill) -> Value {
    match v {
        Value::String(s) if s.contains("{{") => {
            let quoted = Value::String(f.text.clone()).to_string();
            Value::String(fill_str(s, f, &quoted[1..quoted.len() - 1]))
        }
        other => fill(other, f),
    }
}

fn fill(v: &Value, f: &Fill) -> Value {
    match v {
        Value::String(s) if s == "{{n:int}}" => Value::from(f.n),
        Value::String(s) if s.contains("{{") => Value::String(fill_str(s, f, &f.text)),
        Value::Array(a) => Value::Array(a.iter().map(|x| fill(x, f)).collect()),
        Value::Object(o) => Value::Object(o.iter().map(|(k, x)| (k.clone(), fill(x, f))).collect()),
        other => other.clone(),
    }
}

impl Player {
    /// A player for `rec` writing under the test home of `fs`; nothing is
    /// written until [`Player::seek`] (or `restart`).
    pub fn new(rec: Arc<Recording>, fs: FsSink) -> Player {
        let start = clock::parse(&rec.start).unwrap_or(0);
        Player {
            rec,
            fs,
            pos: 0,
            ctx: None,
            last: None,
            sel: 0,
            waiting: false,
            pending: VecDeque::new(),
            after: After::Nothing,
            branch: Vec::new(),
            left_at: None,
            fork: None,
            diverged: true,
            playing: false,
            speed: 1.0,
            generation: 0,
            clock_ms: start,
            rec_ms: start,
            live_clock: false,
            chains: HashMap::new(),
            counter: 0,
            log: VecDeque::new(),
            version: 0,
        }
    }

    pub fn recording(&self) -> &Arc<Recording> {
        &self.rec
    }

    pub fn sink(&self) -> &FsSink {
        &self.fs
    }

    /// Changes on every state change (the host waits on it).
    pub fn version(&self) -> u64 {
        self.version
    }

    /// The time it writes into records now (milliseconds since the epoch):
    /// the recording's clock, or near the wall clock when it plays now.
    pub fn clock_ms(&self) -> i64 {
        self.clock_ms
    }

    pub fn position(&self) -> usize {
        self.pos
    }

    pub fn total(&self) -> usize {
        self.rec.timeline.len()
    }

    pub fn is_playing(&self) -> bool {
        self.playing
    }

    pub fn waiting(&self) -> bool {
        self.waiting
    }

    pub fn set_playing(&mut self, on: bool) {
        if self.playing != on {
            self.playing = on;
            self.version += 1;
        }
    }

    /// Play the recording now (the fake terminal; tests keep the recorded
    /// clock).
    pub fn set_live_clock(&mut self, on: bool) {
        self.live_clock = on;
    }

    pub fn set_speed(&mut self, speed: f64) {
        let s = if speed.is_finite() { speed.clamp(MIN_SPEED, MAX_SPEED) } else { 1.0 };
        if s != self.speed {
            self.speed = s;
            self.version += 1;
        }
    }

    /// Time until the next automatic step at the current speed; `None` when
    /// paused, waiting for the user, or at the end.
    pub fn due(&self) -> Option<Duration> {
        if !self.playing {
            return None;
        }
        let g = if let Some((id, _)) = self.pending.front() {
            self.rec.node(id).map(gap).unwrap_or(0)
        } else if self.waiting || self.pos >= self.total() {
            return None;
        } else {
            gap(&self.rec.timeline[self.pos])
        };
        Some(Duration::from_secs_f64(g as f64 / 1000.0 / self.speed))
    }

    /// The automatic step: the next played node, else the next point unless
    /// the player waits for the user. False when nothing was applied.
    pub fn advance(&mut self, s: &mut dyn Surface) -> Result<bool, String> {
        if let Some((id, f)) = self.pending.pop_front() {
            self.apply_offpath(&id, &f, s)?;
            return Ok(true);
        }
        if self.waiting || self.pos >= self.total() {
            if self.pos >= self.total() && self.playing {
                self.playing = false;
                self.version += 1;
            }
            return Ok(false);
        }
        self.apply_point(s)?;
        Ok(true)
    }

    /// One step now: the next played node, else the next point (a waiting
    /// point is passed on the recorded path).
    pub fn step(&mut self, s: &mut dyn Surface) -> Result<bool, String> {
        if let Some((id, f)) = self.pending.pop_front() {
            self.apply_offpath(&id, &f, s)?;
            return Ok(true);
        }
        if self.pos >= self.total() {
            return Ok(false);
        }
        self.waiting = false;
        self.apply_point(s)?;
        Ok(true)
    }

    /// Off-path nodes waiting to be played.
    pub fn pending(&self) -> usize {
        self.pending.len()
    }

    /// Plays the off-path nodes an input started, now.
    pub fn settle(&mut self, s: &mut dyn Surface) -> Result<(), String> {
        while let Some((id, f)) = self.pending.pop_front() {
            self.apply_offpath(&id, &f, s)?;
        }
        Ok(())
    }

    /// Plays on now until the player waits for the user or the recording
    /// ends.
    pub fn run(&mut self, s: &mut dyn Surface) -> Result<(), String> {
        loop {
            if !self.pending.is_empty() {
                self.settle(s)?;
            } else if self.waiting || self.pos >= self.total() {
                return Ok(());
            } else {
                self.apply_point(s)?;
            }
        }
    }

    /// Back to the first point and playing.
    pub fn restart(&mut self, s: &mut dyn Surface) -> Result<(), String> {
        self.seek(0, s)?;
        self.set_playing(true);
        Ok(())
    }

    /// Where Step Back goes: the position where the player played off-path
    /// nodes since the last point, else the point before; none at the start.
    pub fn back_target(&self) -> Option<usize> {
        self.left_at.or(self.pos.checked_sub(1))
    }

    /// Step Back: a seek to [`Player::back_target`]. False at the start.
    pub fn back(&mut self, s: &mut dyn Surface) -> Result<bool, String> {
        match self.back_target() {
            Some(k) => self.seek(k, s).map(|_| true),
            None => Ok(false),
        }
    }

    /// Takes a branch as if the user chose it: the player after timeline
    /// point `point` (a seek), then the input its rule `rule` names arrives
    /// (`submit_key`: the agent's, for a prompt) and the rule plays, as
    /// [`Player::input`] would. A rule for any message names no input: an
    /// error, as is a point or rule that does not exist.
    pub fn take(&mut self, point: usize, rule: usize, submit_key: &str, s: &mut dyn Surface) -> Result<Reaction, String> {
        let rec = self.rec.clone();
        let node = rec.timeline.get(point).ok_or_else(|| format!("no point {point}"))?;
        let r = node.on.get(rule).ok_or_else(|| format!("{}: no rule {rule}", node.id))?;
        let (input, answer) = named_input(&r.when, submit_key)
            .ok_or_else(|| format!("{}: {} takes the user's own message", node.id, r.when.describe()))?;
        self.seek(point + 1, s)?;
        if let (Some(a), Some(d)) = (answer, &node.dialog) {
            // The selection on the answer first, where the arrow keys leave it.
            self.sel = a.min(d.screens.len() - 1);
            s.screen(rec.screens.get(&d.screens[self.sel]).map(String::as_str).unwrap_or(""));
        }
        let reaction = self.fire(node, rule, r, &input, answer, s);
        self.log_input(&input, &reaction);
        Ok(reaction)
    }

    /// Puts the player after the first `k` points, paused.
    pub fn seek(&mut self, k: usize, s: &mut dyn Surface) -> Result<(), String> {
        let k = k.min(self.total());
        self.pending.clear();
        self.after = After::Nothing;
        self.playing = false;
        self.left_at = None;
        self.fork = None;
        if !self.diverged && k > self.pos {
            // Ahead on the recorded path: append the points in between. (At
            // the current point a rebuild: what the input since changed, a
            // dialog's selection, a fired rule, goes too.)
            while self.pos < k {
                self.waiting = false;
                self.apply_point(s)?;
            }
            self.branch.clear();
            self.version += 1;
            return Ok(());
        }
        // Rebuild from the first point.
        let rec = self.rec.clone();
        self.generation += 1;
        self.rec_ms = clock::parse(&rec.start).unwrap_or(0);
        // Played now: the point sought lands at the wall clock, the ones
        // before it keep their gaps.
        self.clock_ms = if self.live_clock { now_ms() - rec.timeline[..k].iter().map(|n| gap(n) as i64).sum::<i64>() } else { self.rec_ms };
        self.chains.clear();
        self.ctx = None;
        self.last = None;
        self.sel = 0;
        self.waiting = false;
        self.branch.clear();
        self.fs.begin(&rec);
        let mut screen = rec.initial.screen.clone();
        let mut status = rec.initial.status.clone();
        let mut title = Some(rec.terminal.title.clone());
        for n in &rec.timeline[..k] {
            self.tick(n, false);
            self.write_node(n, None)?;
            if let Some(d) = &n.dialog {
                screen = d.screens.get(d.selected).cloned();
            } else if n.screen.is_some() {
                screen = n.screen.clone();
            }
            if n.status.is_some() {
                status = n.status.clone();
            }
            if n.title.is_some() {
                title = n.title.clone();
            }
            self.track(n);
        }
        self.fs.commit(&rec)?;
        self.pos = k;
        self.diverged = false;
        if k > 0 {
            self.waiting = rec.timeline[k - 1].wait;
        }
        if let Some(name) = screen {
            s.screen(rec.screens.get(&name).map(String::as_str).unwrap_or(""));
        } else {
            s.screen("");
        }
        if let Some(st) = status {
            s.status(&st);
        }
        if let Some(t) = title {
            s.title(&t);
        }
        self.version += 1;
        Ok(())
    }

    /// Removes the recording's files (the Test Run switches recordings).
    pub fn clear(&mut self) {
        let rec = self.rec.clone();
        self.fs.clear(&rec);
    }

    /// What arrived in the terminal.
    pub fn input(&mut self, input: Input, s: &mut dyn Surface) -> Reaction {
        let r = self.react(&input, s);
        self.log_input(&input, &r);
        r
    }

    fn log_input(&mut self, input: &Input, r: &Reaction) {
        let entry = LogEntry {
            at: self.last.clone().unwrap_or_else(|| "start".into()),
            input: input.describe(),
            reaction: match r {
                Reaction::Moved { selected } => format!("selection → option {}", selected + 1),
                Reaction::Rule { matched, note, then, .. } => {
                    format!("{matched}{} → {then}", note.as_deref().map(|n| format!(" ({n})")).unwrap_or_default())
                }
                Reaction::Unscripted { .. } => "unscripted answer".into(),
                Reaction::Ignored { why } => format!("ignored: {why}"),
            },
        };
        self.log.push_back(entry);
        while self.log.len() > LOG_KEEP {
            self.log.pop_front();
        }
        self.version += 1;
    }

    fn react(&mut self, input: &Input, s: &mut dyn Surface) -> Reaction {
        let rec = self.rec.clone();
        let ctx = self.ctx.clone().and_then(|id| rec.node(&id).cloned());
        if let Some(node) = &ctx {
            let dialog = node.dialog.as_ref();
            // Enter on a dialog answers with the selected option.
            let answer = match (input, dialog) {
                (Input::Key { name }, Some(_)) if name == "enter" => Some(self.sel),
                _ => None,
            };
            let sel = dialog.map(|_| self.sel);
            for (i, rule) in node.on.iter().enumerate() {
                if matches(rule, input, answer, sel) {
                    return self.fire(node, i, rule, input, answer, s);
                }
            }
            if let (Some(d), Input::Key { name }) = (dialog, input) {
                let (back, fwd) = if d.horizontal { ("left", "right") } else { ("up", "down") };
                let next = if name == back {
                    Some(self.sel.saturating_sub(1))
                } else if name == fwd {
                    Some((self.sel + 1).min(d.screens.len() - 1))
                } else {
                    None
                };
                if let Some(n) = next {
                    self.sel = n;
                    s.screen(rec.screens.get(&d.screens[n]).map(String::as_str).unwrap_or(""));
                    return Reaction::Moved { selected: n };
                }
                if answer.is_some() {
                    return Reaction::Ignored { why: format!("no branch for option {} at {}", self.sel + 1, node.id) };
                }
            }
            if dialog.is_some() {
                return Reaction::Ignored { why: format!("the dialog at {} takes no {}", node.id, input.describe()) };
            }
        }
        if let Input::Prompt { text, .. } = input {
            if !rec.unscripted.is_empty() {
                self.counter += 1;
                let f = Fill { text: text.trim().to_owned(), n: self.counter, answer: None };
                for id in &rec.unscripted {
                    self.pending.push_back((id.clone(), f.clone()));
                }
                self.left_at.get_or_insert(self.pos);
                // A point still waiting for its own input gets it back.
                self.after = match (&self.ctx, self.waiting) {
                    (Some(id), true) => After::Stay(id.clone()),
                    _ => After::Nothing,
                };
                self.playing = true;
                return Reaction::Unscripted { played: rec.unscripted.clone() };
            }
        }
        Reaction::Ignored { why: format!("nothing at {} takes {}", self.last.as_deref().unwrap_or("start"), input.describe()) }
    }

    fn fire(&mut self, node: &Node, index: usize, rule: &Rule, input: &Input, answer: Option<usize>, s: &mut dyn Surface) -> Reaction {
        // `{{n}}` counts the messages that arrived: the nodes an answer or a
        // key plays share the number of the message before them (a retried
        // call and its result name the same call).
        let text = match input {
            Input::Prompt { text, .. } | Input::Paste { text } => {
                self.counter += 1;
                text.trim().to_owned()
            }
            Input::Key { .. } => String::new(),
        };
        let f = Fill { text, n: self.counter, answer };
        for id in &rule.play {
            self.pending.push_back((id.clone(), f.clone()));
        }
        if !rule.play.is_empty() {
            self.left_at.get_or_insert(self.pos);
            // A rule of a timeline point (a node's own rules go on with the
            // branch the point started).
            if let Some(point) = self.rec.index_of(&node.id) {
                self.fork = Some(Fork { point, rule: index });
            }
        }
        let then = rule.then.clone().unwrap_or_else(|| "continue".into());
        self.after = match then.as_str() {
            "continue" => After::Continue,
            "stay" => After::Stay(node.id.clone()),
            id => self.rec.index_of(id).map(After::Goto).unwrap_or(After::Continue),
        };
        if then != "stay" {
            self.ctx = None;
            self.waiting = false;
        }
        self.playing = true;
        if self.pending.is_empty() {
            self.finish(s);
        }
        Reaction::Rule { at: node.id.clone(), matched: rule.when.describe(), note: rule.note.clone(), played: rule.play.clone(), then }
    }

    /// The played nodes are done: go on as the rule said.
    fn finish(&mut self, s: &mut dyn Surface) {
        match std::mem::replace(&mut self.after, After::Nothing) {
            After::Nothing => {}
            After::Continue => self.waiting = false,
            After::Stay(id) => {
                // Back at the point: its screen (the dialog with its default
                // selection) and its rules again.
                if let Some(n) = self.rec.node(&id).cloned() {
                    self.ctx = Some(id);
                    self.waiting = n.wait;
                    self.sel = n.dialog.as_ref().map(|d| d.selected).unwrap_or(0);
                    self.show(&n, s);
                }
            }
            After::Goto(i) => {
                // The points in between were skipped: the files no longer
                // hold the recorded path.
                self.pos = i;
                self.waiting = false;
                self.diverged = true;
            }
        }
    }

    fn apply_point(&mut self, s: &mut dyn Surface) -> Result<(), String> {
        let n = self.rec.timeline[self.pos].clone();
        self.pos += 1;
        self.branch.clear();
        self.left_at = None;
        self.fork = None;
        self.tick(&n, true);
        self.write_node(&n, None)?;
        self.show(&n, s);
        self.track(&n);
        if n.wait {
            self.waiting = true;
        }
        self.version += 1;
        Ok(())
    }

    fn apply_offpath(&mut self, id: &str, f: &Fill, s: &mut dyn Surface) -> Result<(), String> {
        let Some(n) = self.rec.nodes.get(id).cloned() else {
            return Err(format!("no node {id}"));
        };
        self.diverged = true;
        self.tick(&n, true);
        self.write_node(&n, Some(f))?;
        self.show(&n, s);
        self.track(&n);
        self.branch.push(id.to_owned());
        if n.wait {
            // A node that waits takes over: its own rules say how to go on.
            self.waiting = true;
            self.pending.clear();
            self.after = After::Nothing;
        } else if self.pending.is_empty() {
            self.finish(s);
        }
        self.version += 1;
        Ok(())
    }

    /// The clocks move on by the node's gap; a node played (not rebuilt)
    /// on the live clock is stamped no earlier than the wall clock.
    fn tick(&mut self, n: &Node, played: bool) {
        self.rec_ms += gap(n) as i64;
        self.clock_ms += gap(n) as i64;
        if played && self.live_clock {
            self.clock_ms = self.clock_ms.max(now_ms());
        }
    }

    /// The screen and status a node sets.
    fn show(&mut self, n: &Node, s: &mut dyn Surface) {
        if let Some(d) = &n.dialog {
            self.sel = if self.ctx.as_deref() == Some(n.id.as_str()) { self.sel } else { d.selected };
            let name = &d.screens[self.sel.min(d.screens.len() - 1)];
            s.screen(self.rec.screens.get(name).map(String::as_str).unwrap_or(""));
        } else if let Some(name) = &n.screen {
            s.screen(self.rec.screens.get(name).map(String::as_str).unwrap_or(""));
        }
        if let Some(st) = &n.status {
            s.status(st);
        }
        if let Some(t) = &n.title {
            s.title(t);
        }
    }

    /// Which rules apply after a node: its own when it has any (or a
    /// dialog); none once the agent is idle again; else the earlier ones.
    fn track(&mut self, n: &Node) {
        self.last = Some(n.id.clone());
        if !n.on.is_empty() || n.dialog.is_some() {
            if self.ctx.as_deref() != Some(n.id.as_str()) {
                self.sel = n.dialog.as_ref().map(|d| d.selected).unwrap_or(0);
            }
            self.ctx = Some(n.id.clone());
        } else if matches!(n.status.as_deref(), Some("idle") | Some("done")) {
            self.ctx = None;
        }
    }

    fn write_node(&mut self, n: &Node, f: Option<&Fill>) -> Result<(), String> {
        let rec = self.rec.clone();
        let shift = self.clock_ms - self.rec_ms;
        let mut writes: Vec<(&str, &Vec<Value>)> = Vec::new();
        if !n.records.is_empty() {
            writes.push(("main", &n.records));
        }
        for w in &n.write {
            writes.push((w.file.as_str(), &w.records));
        }
        for (file, records) in writes {
            let spec = rec.files.get(file).ok_or_else(|| format!("{}: no file {file}", n.id))?;
            for r in records {
                let r = match f {
                    Some(f) => fill_record(r, f),
                    None => r.clone(),
                };
                let line = match r {
                    Value::String(s) => s,
                    Value::Object(o) => {
                        let mut m = spec.base.clone();
                        for (k, v) in o {
                            m.insert(k, v);
                        }
                        if let Some(c) = &spec.chain {
                            if m.contains_key(&c.id) && !m.contains_key(&c.parent) {
                                m.insert(c.parent.clone(), self.chains.get(file).cloned().unwrap_or(Value::Null));
                            }
                            if let Some(id) = m.get(&c.id) {
                                self.chains.insert(file.to_owned(), id.clone());
                            }
                        }
                        let mut v = Value::Object(m);
                        move_times(&mut v, &spec.times, shift);
                        // The clock field: the record's own time moves like the others.
                        if let (Some(c), Value::Object(m)) = (&spec.clock, &mut v) {
                            match m.get_mut(&c.field) {
                                Some(t) if shift != 0 => moved(t, shift),
                                Some(_) => {}
                                None => {
                                    m.insert(c.field.clone(), clock::format(self.clock_ms, c.format.as_deref().unwrap_or("iso_ms")));
                                }
                            }
                        }
                        v.to_string()
                    }
                    other => other.to_string(),
                };
                self.fs.append(&spec.path, &line)?;
            }
        }
        if !n.sql.is_empty() {
            let mut ops: Vec<Value> = match f {
                Some(f) => n.sql.iter().map(|o| fill(o, f)).collect(),
                None => n.sql.clone(),
            };
            if let Some(db) = &rec.db {
                for o in &mut ops {
                    move_times(o, &db.times, shift);
                }
            }
            self.fs.sql(&ops, self.clock_ms)?;
        }
        Ok(())
    }

    pub fn state(&self) -> State {
        let rec = &self.rec;
        let last = self.last.as_deref().and_then(|id| rec.node(id));
        let ctx = self.ctx.as_deref().and_then(|id| rec.node(id));
        State {
            recording: rec.id.clone(),
            agent: rec.agent.clone(),
            index: self.pos,
            total: self.total(),
            at: self.last.clone(),
            kind: last.map(|n| n.kind.clone()),
            covers: last.map(|n| n.covers.clone()).unwrap_or_default(),
            branch: self.branch.clone(),
            waiting: self.waiting,
            hint: ctx.filter(|_| self.waiting).and_then(|n| n.hint.clone()),
            expects: ctx
                .map(|n| n.on.iter().map(|r| format!("{}{}", r.when.describe(), r.note.as_deref().map(|x| format!(": {x}")).unwrap_or_default())).collect())
                .unwrap_or_default(),
            dialog: ctx.and_then(|n| n.dialog.as_ref()).map(|d| (self.sel, d.screens.len())),
            playing: self.playing,
            speed: self.speed,
            generation: self.generation,
            ended: self.pos >= self.total() && self.pending.is_empty() && !self.waiting,
            log: self.log.iter().cloned().collect(),
            fork: self.fork,
            back_to: self.back_target(),
        }
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// The times `v` holds at `pointers`, moved by `by` milliseconds.
fn move_times(v: &mut Value, pointers: &[String], by: i64) {
    if by == 0 {
        return;
    }
    for p in pointers {
        if let Some(t) = v.pointer_mut(p) {
            moved(t, by);
        }
    }
}

/// A time a record holds, moved by `by` milliseconds and written in its own
/// form: an integer is epoch seconds below 10^11, else epoch milliseconds; a
/// string is RFC 3339 in UTC (with milliseconds when it had a fraction).
fn moved(v: &mut Value, by: i64) {
    match v {
        Value::Number(n) => {
            if let Some(x) = n.as_i64() {
                *v = if x.abs() < 100_000_000_000 { (x * 1000 + by).div_euclid(1000) } else { x + by }.into();
            }
        }
        Value::String(s) => {
            if let Some(ms) = clock::parse(s) {
                let fmt = if s.get(19..).is_some_and(|r| r.starts_with('.')) { "iso_ms" } else { "iso" };
                *v = clock::format(ms + by, fmt);
            }
        }
        _ => {}
    }
}

/// `sel`: the dialog's screen shown, when the node has a dialog.
fn matches(rule: &Rule, input: &Input, answer: Option<usize>, sel: Option<usize>) -> bool {
    let w = &rule.when;
    let mut any_field = false;
    if w.selected.is_some() && w.selected != sel {
        return false;
    }
    if let Some(a) = w.answer {
        any_field = true;
        if answer != Some(a) {
            return false;
        }
    }
    if let Some(k) = &w.key {
        any_field = true;
        if answer.is_some() || !matches!(input, Input::Key { name } if name == k) {
            return false;
        }
    }
    if let Some(p) = &w.prompt {
        any_field = true;
        match input {
            Input::Prompt { text, .. } if p == "*" || text.trim() == p.trim() => {}
            _ => return false,
        }
    }
    if let Some(c) = &w.contains {
        any_field = true;
        match input {
            Input::Prompt { text, .. } if text.to_lowercase().contains(&c.to_lowercase()) => {}
            _ => return false,
        }
    }
    any_field || w.any
}

#[cfg(test)]
#[path = "player_tests.rs"]
mod tests;
