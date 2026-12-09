//! Test Run (`--backend fake --testrun-home DIR`): a recorded agent
//! conversation (`yahui_testrun`) played into a fake terminal, so that the
//! real source, hub and UI render it.
//!
//! The world is one session ([`SESSION`]) with one workspace "Test Run",
//! one tab and two panes side by side: the agent's terminal and a mirror
//! terminal (no agent) that shows the agent's TUI frames, the screen the
//! adapter reads, for comparing with the chat. The capabilities are terminal
//! views and agent input only: nothing in this world can be closed, split
//! or moved.
//!
//! A [`TestRun`] holds the player. Its [`Surface`] writes the screen into
//! the agent terminal (what `terminal_screen` returns, as `fake.set_screen`
//! does) and repaints both terminals' views with it, the status into the
//! terminal's status, the title into its title. Loading a recording starts
//! a placeholder child process that stands for the agent: its pid and start
//! time are what the binding proves, and the terminal reports the
//! recording's session (the report file's path, or opencode's session id).
//! Each load starts a new placeholder: the source keeps the first session
//! it bound for a process.
//!
//! What the adapter types into the agent terminal (`agent_input`) goes to
//! the player. A thread plays on while the player plays: it waits
//! [`Player::due`] and calls [`Player::advance`]; any control call wakes it.
//!
//! The control methods (`fake.testrun.*`, see [`TestRun::control`]) answer
//! with the state: [`yahui_testrun::State`] plus `loaded`, `version`
//! (changes with every visible change; `fake.testrun.wait` long-polls on
//! it), `name`, `timeline`, `playback_error` (the last one) and `pid`
//! (the placeholder process).

use super::{
    invalid, FLayout, FPane, FStatus, FTab, FTerminal, FWorkspace, FakeBackend, FakeWorld,
    SessionWorld,
};
use crate::backend::{AgentInput, AGENT_INPUT_CAPABILITY, AGENT_PASTE_CAPABILITY, TERMINAL_VIEW_CAPABILITY};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};
use tracing::{info, warn};
use yahui_protocol::ApiError;
use yahui_testrun::model::Report;
use yahui_testrun::{FsSink, Input, Player, Surface};

/// The Test Run session (native name).
pub const SESSION: &str = "testrun";
/// The agent's terminal and the mirror terminal (native IDs).
pub const AGENT_TERM: &str = "term-1";
pub const MIRROR_TERM: &str = "term-2";
const WORKSPACE: &str = "ws-1";
const TAB: &str = "tab-1";
const LABEL: &str = "Test Run";

/// The program that stands for the agent: it lives until it is killed or
/// its stdin (a pipe this process holds) closes, so it never outlives the
/// source, even one that was killed.
const PLACEHOLDER: &str = "/bin/cat";

/// The longest `fake.testrun.wait`.
const MAX_WAIT: Duration = Duration::from_secs(60);

/// The Test Run world: see the module docs.
pub(super) fn world(home: &Path) -> FakeWorld {
    let home = home.to_string_lossy().into_owned();
    let term = |id: &str, title: Option<&str>| FTerminal {
        id: id.into(),
        cwd: Some(home.clone()),
        title: title.map(Into::into),
        argv: Vec::new(),
        finished: false,
        parent: None,
        status: None,
        agent: None,
        pid: None,
        screen: None,
        screen_after: None,
        screen_on_key: Vec::new(),
        screen_on_paste: None,
        reported: None,
        busy: None,
    };
    let leaf = |pane: &str, t: &str| {
        Box::new(FLayout::Pane(FPane {
            id: pane.into(),
            title: None,
            terminal: Some(t.into()),
            panel: None,
        }))
    };
    let session = SessionWorld {
        epoch: 1,
        stale: false,
        corrupt: false,
        capabilities: [TERMINAL_VIEW_CAPABILITY, AGENT_INPUT_CAPABILITY, AGENT_PASTE_CAPABILITY]
            .map(String::from)
            .to_vec(),
        workspaces: vec![FWorkspace {
            id: WORKSPACE.into(),
            label: Some(LABEL.into()),
            folder: home.clone(),
            tabs: vec![FTab {
                id: TAB.into(),
                label: LABEL.into(),
                layout: Some(FLayout::Split {
                    axis: "horizontal".into(),
                    ratio: 0.5,
                    first: leaf("pane-1", AGENT_TERM),
                    second: leaf("pane-2", MIRROR_TERM),
                }),
                zoomed: None,
            }],
            active_tab: Some(TAB.into()),
            repo: None,
            checkout: None,
            branch: None,
        }],
        terminals: vec![term(AGENT_TERM, None), term(MIRROR_TERM, Some("Screen"))],
        repos: Vec::new(),
    };
    FakeWorld {
        next_id: 100,
        sessions: BTreeMap::from([(SESSION.to_owned(), session)]),
        exec_log: Vec::new(),
        input_log: Vec::new(),
    }
}

fn agent_term(w: &mut FakeWorld) -> Result<&mut FTerminal, ApiError> {
    w.sessions
        .get_mut(SESSION)
        .and_then(|s| s.terminals.iter_mut().find(|t| t.id == AGENT_TERM))
        .ok_or_else(|| invalid("the Test Run terminal is gone"))
}

/// The agent's terminal as the player drives it.
struct Term<'a>(&'a FakeBackend);

impl Surface for Term<'_> {
    fn screen(&mut self, frame: &str) {
        let fb = self.0;
        let _ = fb.mutate(|w| {
            agent_term(w)?.screen = Some(frame.to_owned());
            Ok(())
        });
        // A terminal shows the frame from its top-left corner, line by line.
        let shown = frame.replace("\r\n", "\n").replace('\n', "\r\n");
        fb.views.repaint(SESSION, MIRROR_TERM, shown.as_bytes());
        fb.views.repaint(SESSION, AGENT_TERM, shown.as_bytes());
    }

    fn status(&mut self, state: &str) {
        let _ = self.0.mutate(|w| {
            agent_term(w)?.status = Some(FStatus {
                state: state.to_owned(),
                reason: None,
                observed_at: crate::time::now_rfc3339(),
            });
            Ok(())
        });
        self.0.invalidate(SESSION);
    }

    fn title(&mut self, title: &str) {
        let _ = self.0.mutate(|w| {
            agent_term(w)?.title = Some(title.to_owned());
            Ok(())
        });
        self.0.invalidate(SESSION);
    }
}

struct Inner {
    player: Option<Player>,
    placeholder: Option<Child>,
    /// Bumped by every control call: the playing thread recomputes its wait.
    wake: u64,
    /// The state's version (see the module docs).
    version: u64,
    /// The player's own version when `version` last changed.
    seen: Option<u64>,
    /// The last playback error (a record that could not be written).
    error: Option<String>,
    stop: bool,
}

/// The Test Run controller of a fake backend (see the module docs).
pub struct TestRun {
    home: PathBuf,
    backend: Weak<FakeBackend>,
    inner: Mutex<Inner>,
    cv: Condvar,
    version: tokio::sync::watch::Sender<u64>,
}

impl TestRun {
    pub(super) fn new(home: PathBuf, backend: Weak<FakeBackend>) -> Arc<TestRun> {
        Arc::new(TestRun {
            home,
            backend,
            inner: Mutex::new(Inner {
                player: None,
                placeholder: None,
                wake: 0,
                version: 1,
                seen: None,
                error: None,
                stop: false,
            }),
            cv: Condvar::new(),
            version: tokio::sync::watch::Sender::new(1),
        })
    }

    /// The test home (the agents' `$HOME`).
    pub fn home(&self) -> &Path {
        &self.home
    }

    /// Starts the playing thread (once, after the backend exists).
    pub(super) fn start(self: &Arc<Self>) {
        let me = self.clone();
        std::thread::Builder::new()
            .name("testrun-play".into())
            .spawn(move || me.play_loop())
            .expect("spawn the Test Run thread");
    }

    /// Stops the playing thread and the placeholder (the source exits).
    pub fn shutdown(&self) {
        let mut g = self.inner.lock().unwrap();
        g.stop = true;
        kill(&mut g.placeholder);
        self.cv.notify_all();
    }

    fn play_loop(self: Arc<Self>) {
        loop {
            let mut g = self.inner.lock().unwrap();
            let due = loop {
                if g.stop {
                    return;
                }
                match g.player.as_ref().and_then(Player::due) {
                    Some(d) => break d,
                    None => g = self.cv.wait(g).unwrap(),
                }
            };
            let wake = g.wake;
            let deadline = Instant::now() + due;
            let mut woken = false;
            while !g.stop {
                let now = Instant::now();
                if now >= deadline {
                    break;
                }
                g = self.cv.wait_timeout(g, deadline - now).unwrap().0;
                if g.wake != wake {
                    woken = true;
                    break;
                }
            }
            if g.stop {
                return;
            }
            if woken {
                continue;
            }
            let Some(fb) = self.backend.upgrade() else { return };
            if let Some(p) = g.player.as_mut() {
                if let Err(e) = p.advance(&mut Term(&fb)) {
                    warn!(error = %e, "Test Run: playback stopped");
                    p.set_playing(false);
                    g.error = Some(e);
                }
            }
            self.publish(&mut g, false);
            // The backend may be gone meanwhile: its drop takes this lock.
            drop(g);
            drop(fb);
        }
    }

    /// After a change: a new version when the player's state changed (or
    /// `force`), and the playing thread recomputes its wait.
    fn publish(&self, g: &mut Inner, force: bool) {
        let now = g.player.as_ref().map(Player::version);
        if force || now != g.seen {
            g.seen = now;
            g.version += 1;
            self.version.send_replace(g.version);
        }
        g.wake += 1;
        self.cv.notify_all();
    }

    fn state_of(&self, g: &Inner) -> Value {
        let Some(p) = &g.player else {
            return json!({"loaded": false, "version": g.version, "playback_error": g.error});
        };
        let rec = p.recording();
        let mut v = serde_json::to_value(p.state()).expect("state serializes");
        v["loaded"] = json!(true);
        v["version"] = json!(g.version);
        v["name"] = json!(rec.name);
        v["timeline"] = yahui_testrun::bundle::timeline(rec);
        v["playback_error"] = json!(g.error);
        v["pid"] = json!(g.placeholder.as_ref().map(Child::id));
        v
    }

    /// The current state.
    pub fn state(&self) -> Value {
        self.state_of(&self.inner.lock().unwrap())
    }

    /// `fake.testrun.wait {after, timeout_ms}`: the state once its version
    /// is above `after`, or at the timeout.
    pub async fn wait(&self, p: &Value) -> Result<Value, ApiError> {
        let after = p.get("after").and_then(Value::as_u64).unwrap_or(0);
        let timeout = Duration::from_millis(p.get("timeout_ms").and_then(Value::as_u64).unwrap_or(25_000)).min(MAX_WAIT);
        let mut rx = self.version.subscribe();
        let _ = tokio::time::timeout(timeout, rx.wait_for(|v| *v > after)).await;
        Ok(self.state())
    }

    /// What the adapter typed into the agent terminal.
    pub(super) fn typed(&self, fb: &FakeBackend, input: &AgentInput) {
        let input = match input {
            AgentInput::Prompt { text, submit_key } => Input::Prompt { text: text.clone(), key: (*submit_key).to_owned() },
            // The player has no literal-text input: to a recording, text
            // without a submit key is a paste.
            AgentInput::Paste { text } | AgentInput::Text { text } => Input::Paste { text: text.clone() },
            AgentInput::Key { key } => Input::Key { name: (*key).to_owned() },
        };
        let mut g = self.inner.lock().unwrap();
        if let Some(p) = g.player.as_mut() {
            let r = p.input(input, &mut Term(fb));
            info!(reaction = ?r, "Test Run: input");
        }
        self.publish(&mut g, false);
    }

    /// The `fake.testrun.*` methods:
    ///
    /// - `catalog`: the built-in recordings and the message types per agent
    ///   (`yahui_testrun::bundle::catalog`).
    /// - `load {recording, index}`: switches to a recording (the previous
    ///   one's files removed, a new placeholder process, the terminal set
    ///   up as the agent's) and puts the player after `index` points.
    /// - `play`, `pause`, `step`, `back` (Step Back: [`Player::back`]),
    ///   `seek {index}`, `restart`, `speed {value}`.
    /// - `take {index, rule}`: takes the branch of timeline point `index`
    ///   that rule `rule` plays, as if the user chose it ([`Player::take`]);
    ///   answers `{reaction, state}`.
    /// - `input {kind: prompt|paste|key, text?, key?}`: input as the adapter
    ///   types it (a prompt's key defaults to the agent's submit key);
    ///   answers `{reaction, state}`.
    /// - `state`; `wait {after, timeout_ms}` (asynchronous, [`TestRun::wait`]).
    ///
    /// Every method but `catalog`, `input` and `take` answers with the state.
    pub(super) fn control(&self, fb: &FakeBackend, method: &str, p: &Value) -> Result<Value, ApiError> {
        let name = method.strip_prefix("fake.testrun.").unwrap_or(method);
        if name == "catalog" {
            return Ok(yahui_testrun::bundle::catalog());
        }
        let mut g = self.inner.lock().unwrap();
        if name == "load" {
            let r = self.load(fb, &mut g, p);
            self.publish(&mut g, true);
            r?;
            return Ok(self.state_of(&g));
        }
        if name == "state" {
            return Ok(self.state_of(&g));
        }
        let player = g.player.as_mut().ok_or_else(|| invalid("no recording is loaded (fake.testrun.load)"))?;
        let index = || p.get("index").and_then(Value::as_u64).map(|i| i as usize).ok_or_else(|| invalid("missing index"));
        let mut out = None;
        let r = match name {
            "play" => {
                player.set_playing(true);
                Ok(())
            }
            "pause" => {
                player.set_playing(false);
                Ok(())
            }
            "step" => player.step(&mut Term(fb)).map(|_| ()),
            "back" => player.back(&mut Term(fb)).map(|_| ()),
            "seek" => player.seek(index()?, &mut Term(fb)),
            "take" => {
                let rule = p.get("rule").and_then(Value::as_u64).ok_or_else(|| invalid("missing rule"))? as usize;
                // A prompt's key, as the adapter would send it.
                let submit = yahui_agents::agents::find(&player.recording().agent).and_then(|d| d.input).map(|i| i.submit_key).unwrap_or("enter");
                player.take(index()?, rule, submit, &mut Term(fb)).map(|r| {
                    out = Some(serde_json::to_value(r).expect("reaction serializes"));
                })
            }
            "restart" => player.restart(&mut Term(fb)),
            "speed" => {
                let v = p.get("value").and_then(Value::as_f64).ok_or_else(|| invalid("missing value"))?;
                player.set_speed(v);
                Ok(())
            }
            "input" => {
                let s = |k: &str| p.get(k).and_then(Value::as_str).map(str::to_owned);
                let input = match p.get("kind").and_then(Value::as_str) {
                    Some("prompt") => {
                        let text = s("text").ok_or_else(|| invalid("missing text"))?;
                        let key = match s("key") {
                            Some(k) => k,
                            None => yahui_agents::agents::find(&player.recording().agent)
                                .and_then(|d| d.input)
                                .map(|i| i.submit_key.to_owned())
                                .ok_or_else(|| invalid("the agent takes no input"))?,
                        };
                        Input::Prompt { text, key }
                    }
                    Some("paste") => Input::Paste { text: s("text").ok_or_else(|| invalid("missing text"))? },
                    Some("key") => Input::Key { name: s("key").ok_or_else(|| invalid("missing key"))? },
                    other => return Err(invalid(format!("unknown input kind {other:?}"))),
                };
                let r = player.input(input, &mut Term(fb));
                out = Some(serde_json::to_value(r).expect("reaction serializes"));
                Ok(())
            }
            _ => {
                return Err(ApiError::new(
                    yahui_protocol::ApiErrorCode::Unknown("method_not_found".into()),
                    method,
                    yahui_protocol::Retry::Never,
                ))
            }
        };
        if let Err(e) = &r {
            g.error = Some(e.clone());
        }
        self.publish(&mut g, false);
        r.map_err(invalid)?;
        let state = self.state_of(&g);
        Ok(match out {
            Some(reaction) => json!({"reaction": reaction, "state": state}),
            None => state,
        })
    }

    fn load(&self, fb: &FakeBackend, g: &mut MutexGuard<'_, Inner>, p: &Value) -> Result<(), ApiError> {
        let id = p.get("recording").and_then(Value::as_str).ok_or_else(|| invalid("missing recording"))?;
        let rec = yahui_testrun::bundle::recording(id).ok_or_else(|| invalid(format!("no recording {id}")))?;
        let index = p.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
        let sink = FsSink::new(&self.home).map_err(invalid)?;
        let cwd = sink.path(&rec.terminal.cwd).map_err(invalid)?;
        let reported = match &rec.terminal.report {
            Report::File(name) => {
                let spec = rec.files.get(name).ok_or_else(|| invalid(format!("{id}: no file {name}")))?;
                ("path", sink.path(&spec.path).map_err(invalid)?.to_string_lossy().into_owned())
            }
            Report::Id(sid) => ("id", sid.clone()),
        };
        std::fs::create_dir_all(&cwd).map_err(|e| invalid(format!("{}: {e}", cwd.display())))?;

        // The previous recording ends: its files and its process go, and
        // the terminal has no agent until the new one is set up.
        if let Some(mut old) = g.player.take() {
            old.clear();
        }
        kill(&mut g.placeholder);
        g.error = None;
        fb.mutate(|w| {
            let t = agent_term(w)?;
            t.agent = None;
            t.pid = None;
            t.reported = None;
            t.status = None;
            Ok(())
        })?;
        fb.invalidate(SESSION);

        let child = Command::new(PLACEHOLDER)
            .current_dir(&cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| invalid(format!("{PLACEHOLDER}: {e}")))?;
        let pid = child.id();
        g.placeholder = Some(child);

        let mut player = Player::new(rec.clone(), sink);
        player.set_live_clock(true);
        player.seek(index, &mut Term(fb)).map_err(invalid)?;
        // The agent runs in the terminal and reports its session.
        fb.mutate(|w| {
            let s = w.sessions.get_mut(SESSION).ok_or_else(|| invalid("no Test Run session"))?;
            if let Some(tab) = s.workspaces.iter_mut().flat_map(|w| &mut w.tabs).find(|t| t.id == TAB) {
                tab.label = rec.name.clone();
            }
            let t = agent_term(w)?;
            t.agent = Some(rec.agent.clone());
            t.pid = Some(pid);
            t.cwd = Some(cwd.to_string_lossy().into_owned());
            t.argv = rec.terminal.argv.clone();
            t.reported = Some((rec.agent.clone(), reported.0.to_owned(), reported.1.clone()));
            Ok(())
        })?;
        fb.invalidate(SESSION);
        info!(recording = %rec.id, index, pid, "Test Run: loaded");
        g.player = Some(player);
        Ok(())
    }
}

fn kill(child: &mut Option<Child>) {
    if let Some(mut c) = child.take() {
        let _ = c.kill();
        let _ = c.wait();
    }
}

#[cfg(test)]
#[path = "testrun_tests.rs"]
mod tests;
