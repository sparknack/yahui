//! Starting an agent in a terminal's shell (docs/03-agents/03.03 §2.2,
//! 02.06 "Agent 启动", protocol/agent-launch.md): `agent.launch` accepted
//! and typed once, the launch watcher, `launch.answer` and `launch.send`,
//! the hand-over to the binder, and the installed-agent probe.
//!
//! # A launch's life
//!
//! Accepted (the agent is installed here, YOLO only where it has such a
//! mode, no launch that is not final on the terminal, an idle terminal):
//! the terminal shows `starting` at once, the screen is read once (the
//! shell before the line is typed), then the backend types the line once
//! ([`Backend::launch_agent`], never again). A refusal removes the launch;
//! an unknown outcome keeps it (the screen will tell). From then the
//! watcher reads the screen; [`crate::launch::track`] decides the state.
//! A terminal the catalog has an agent or another program in front of
//! (`Terminal.agent`, `Terminal.busy`: the backend's reports as last read,
//! which can lag behind the shell) is read again until the command's
//! deadline before the launch is refused `terminal_busy`.
//! The launch goes when the binder binds the agent's session (in that
//! catalog change, [`AgentService::decorate_launch`]), when the terminal
//! ends, when the agent ends after the user declined an ask, or when a new
//! `agent.launch` replaces a final one.
//!
//! # The watcher (the bound)
//!
//! The watcher is a task of its own: the binder's rounds (process lookups
//! of up to 4 s each) and the conversation poller never hold back a
//! launch's reads. Only terminals with a launch that is not final are
//! read: every [`LAUNCH_EVERY`] while `starting`, every [`LAUNCH_SLOW`]
//! otherwise (`asking`, `ready`, a `needs_terminal` that is not final),
//! never while Yahui types into the terminal. Each read is one screen read
//! ([`READ_TIMEOUT`]) and, at the same time, where the catalog does not
//! say whether the shell is in the foreground (`Terminal.busy`), one
//! process lookup; the terminals due are read at the same time.
//!
//! # The hand-over
//!
//! The binder's round leaves out terminals with a launch that is not
//! final; the watcher probes them for the agent's session itself
//! ([`AgentService::probe`]), one probe at a time per launch, on a task of
//! its own (a slow process lookup never holds back the reads): every
//! `bind_interval` from when the line is typed, and at once when a read
//! shows something new of the agent's own (its input box, an ask, a screen
//! passed by keys) and when the launch becomes `ready`. The agents that
//! write their session at start are bound as soon as their screen is up;
//! the launch ends in that catalog change.
//!
//! # The probe
//!
//! The installed agents (`Runtime.launchers`): [`crate::launch::probe`] at
//! start, every [`probe::PROBE_EVERY`], and right after a launch found no
//! such command.

use super::screen::{not_sent, Answering, Quiet, CONFIRM_WAIT, READ_TIMEOUT};
use super::*;
use crate::launch::adapter::{self, After, Def, LaunchScreen, Shell};
use crate::launch::probe;
use crate::launch::track::{self, Step, Track};
use yahui_agents::screen::{self as scr, InputBox, Screen};
use yahui_protocol::catalog::Lifecycle;
use yahui_protocol::command::{AgentLaunch, LaunchAnswer, LaunchSend, ManagementCommand, ManagementResult};

/// How often a `starting` launch's terminal is read.
pub(super) const LAUNCH_EVERY: Duration = Duration::from_millis(300);
/// How often any other launch's terminal is read.
const LAUNCH_SLOW: Duration = Duration::from_secs(1);
/// The read of the shell before the line is typed.
const BEFORE_READ: Duration = Duration::from_secs(1);
/// How often a terminal the catalog has a program in front of is read
/// again while a launch waits for its shell.
const IDLE_RETRY: Duration = Duration::from_millis(200);
/// How often the screen is read while an answer waits for it.
const ANSWER_POLL: Duration = Duration::from_millis(250);

/// A launch the source runs (at most one per terminal).
pub(super) struct Launch {
    id: LaunchId,
    def: Def,
    /// The command line as typed.
    command: String,
    session: String,
    native: String,
    track: Track,
    /// The terminal's binding token when the launch was accepted: a
    /// binding with another token is the launched agent's.
    token_at_launch: Option<BindingToken>,
    /// The shell's screen right before the line was typed.
    before: Option<Arc<Screen>>,
    /// The line was typed (or may have been): the watcher reads.
    typed: bool,
    /// A program other than the shell was in the foreground since.
    away: bool,
    /// An answer or a message is being typed: the watcher keeps off.
    busy: bool,
    next_read: Instant,
    /// A binding probe of the terminal runs ([`AgentService::probe_launch`]).
    probing: bool,
    /// When the next binding probe is due.
    next_probe: Instant,
    /// What of the agent's own the reads last showed ([`shown_of`]).
    shown: Option<&'static str>,
}

/// What an answer or a message needs of its launch (the launch held busy).
struct Held {
    def: Def,
    session: String,
    native: String,
    command: String,
    before: Option<Arc<Screen>>,
}

/// A launch's ask answered (`launch.answer`, the launch held): keys as the
/// launch types them ([`Backend::launch_input`]), the screen as its launch
/// reader reads it (an ask is its dialog; anything else is no dialog),
/// nothing recorded.
struct Launching<'a> {
    h: &'a Held,
    terminal: &'a TerminalId,
    launch: &'a LaunchId,
}

impl Answering for Launching<'_> {
    fn terminal(&self) -> &TerminalId {
        self.terminal
    }

    async fn input(&self, svc: &AgentService, input: AgentInput) -> Result<(), ApiError> {
        let backend: Arc<dyn Backend> = svc.engine.backend().clone();
        backend.launch_input(&self.h.session, &self.h.native, input).await
    }

    async fn read(&self, svc: &AgentService) -> Result<ScreenState, ApiError> {
        Ok(match svc.read_held(self.h).await? {
            LaunchScreen::Ask(a) => ScreenState::Dialog { dialog: a.dialog },
            _ => ScreenState::Unknown { why: "no_ask" },
        })
    }

    fn request_id(&self, d: &scr::Dialog) -> RequestId {
        track::ask_id(self.launch.as_str(), d)
    }

    fn quiet<'s>(&self, _: &'s AgentService) -> Option<Quiet<'s>> {
        None
    }
}

fn refused(r: LaunchRefusal, msg: &str) -> ApiError {
    refusal(r.code(), &r.word(), msg)
}

fn screen_of(t: &crate::backend::ScreenText) -> Screen {
    if t.ansi {
        Screen::from_ansi(&t.text)
    } else {
        Screen::from_text(&t.text)
    }
}

/// What of the agent's own a read shows: its input box, an ask, a screen
/// passed by keys. `None`: the shell, a start screen, an unknown screen.
fn shown_of(s: &LaunchScreen) -> Option<&'static str> {
    match s {
        LaunchScreen::Ready { .. } => Some("input"),
        LaunchScreen::Ask(_) => Some("ask"),
        LaunchScreen::Pass { .. } => Some("pass"),
        _ => None,
    }
}

fn hash_of(text: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    h.finish()
}

/// Whether a program other than the shell is in the terminal's foreground,
/// by the backend's process facts (Herdr: the foreground processes and the
/// shell's pid). `None`: they do not say.
fn other_in_front(f: &yahui_agents::binding::ProcessFacts) -> Option<bool> {
    if f.candidates.is_empty() {
        return None;
    }
    let shell = |pid: u32| f.root_pid == Some(pid) || f.procs.iter().any(|p| p.pid == pid && p.name.as_deref().is_some_and(adapter::is_shell));
    Some(!f.candidates.iter().all(|p| shell(*p)))
}

impl AgentService {
    /// The installed-agent probe, forever (see the module docs).
    pub(super) async fn probe_loop(self: Arc<Self>) {
        let defs = adapter::all();
        let names: Vec<&'static str> = defs.iter().map(|d| d.executable()).collect();
        let shell = probe::login_shell();
        loop {
            if let Some(found) = probe::run(&shell, &names).await {
                let launchers = defs.iter().filter(|d| found.iter().any(|f| f == d.executable())).map(|d| d.launcher()).collect();
                if self.engine.set_launchers(launchers) {
                    info!(shell = %shell.display(), found = ?found, "installed agents");
                }
            }
            tokio::select! {
                _ = tokio::time::sleep(probe::PROBE_EVERY) => {}
                _ = self.launch_probe.notified() => {}
            }
        }
    }

    /// A launch command, dispatched (the runtime is live, its epoch checked
    /// and the command's capability listed). `terminal` is the public id;
    /// `native` the command with native ids; `deadline` the dispatch
    /// deadline. Errors are refusals (nothing typed) or `outcome_unknown`.
    pub async fn launch_command(
        self: &Arc<Self>,
        command: &CommandId,
        rt: &RuntimeView,
        terminal: &TerminalId,
        native: &ManagementCommand,
        deadline: Instant,
    ) -> Result<ManagementResult, ApiError> {
        match native {
            ManagementCommand::AgentLaunch(c) => self.launch(command, rt, terminal, c, deadline).await,
            ManagementCommand::LaunchAnswer(c) => self.launch_answer(command, terminal, c).await.map(ManagementResult::LaunchAnswered),
            ManagementCommand::LaunchSend(c) => self.launch_send(command, terminal, c).await.map(|()| ManagementResult::Empty),
            other => Err(api(ApiErrorCode::CommandNotSupported, format!("{} is not a launch command", other.kind().as_str()), Retry::Never)),
        }
    }

    /// `agent.launch` (see the module docs). `c.terminal_id` is native.
    async fn launch(self: &Arc<Self>, command: &CommandId, rt: &RuntimeView, terminal: &TerminalId, c: &AgentLaunch, deadline: Instant) -> Result<ManagementResult, ApiError> {
        let installed = self.engine.launchers().iter().any(|l| l.agent == c.agent);
        let def = adapter::definition(&c.agent)
            .filter(|_| installed)
            .ok_or_else(|| refused(LaunchRefusal::AgentUnknown, "this machine has no such agent to start"))?;
        if c.yolo && !def.has_yolo() {
            return Err(refused(LaunchRefusal::YoloUnsupported, "this agent has no mode that skips its approvals"));
        }
        let id = LaunchId::from(format!("ln_{}", yahui_agents::follower::short_hash(command.as_str().as_bytes()).trim_start_matches('g')));
        let line = def.line(c.yolo);
        let mut reread = false;
        loop {
            let Some(t) = self.engine.terminal(terminal.as_str()).filter(|t| t.lifecycle == Lifecycle::Live) else {
                return Err(api(ApiErrorCode::TargetStale, "the terminal has ended", Retry::AfterResync));
            };
            {
                let mut inner = self.inner.lock().unwrap();
                // Before the foreground: the agent being started is that program.
                if inner.launches.get(terminal).is_some_and(|l| !l.track.state.is_final()) {
                    return Err(refused(LaunchRefusal::LaunchActive, "an agent is already starting in this terminal"));
                }
                if t.agent.is_none() && t.busy != Some(true) {
                    if inner.gates.contains_key(terminal) {
                        return Err(refused(LaunchRefusal::TerminalBusy, "Yahui is typing into this terminal"));
                    }
                    let token_at_launch = inner.bindings.get(terminal).and_then(|b| b.token.clone());
                    let now = Instant::now();
                    inner.launches.insert(
                        terminal.clone(),
                        Launch {
                            id: id.clone(),
                            def,
                            command: line.command.clone(),
                            session: rt.session.clone(),
                            native: c.terminal_id.as_str().to_owned(),
                            track: Track::new(now, self.cfg.launch_ready_hold),
                            token_at_launch,
                            before: None,
                            typed: false,
                            away: false,
                            busy: false,
                            next_read: now,
                            probing: false,
                            next_probe: now,
                            shown: None,
                        },
                    );
                    break;
                }
            }
            // An agent (or another program) in the foreground as the
            // catalog has it: the line would go into it. `Terminal.agent`
            // and `busy` are the backend's reports as last read, which can
            // lag behind the shell (a launch the screen alone made final):
            // the runtime is read again until the command's deadline.
            let pause = if reread { IDLE_RETRY } else { Duration::ZERO };
            if Instant::now() + pause >= deadline {
                return Err(refused(LaunchRefusal::TerminalBusy, "a program is in the terminal's foreground"));
            }
            if reread {
                tokio::time::sleep(pause).await;
            } else {
                debug!(terminal = %terminal, "a program is in the terminal's foreground as published; reading it again until the deadline");
            }
            self.engine.reread(&rt.session).await;
            reread = true;
        }
        info!(terminal = %terminal, agent = def.kind(), launch = %id, yolo = c.yolo, "starting an agent");
        self.engine.republish();
        let backend: Arc<dyn Backend> = self.engine.backend().clone();
        let native = c.terminal_id.as_str();
        let before = match tokio::time::timeout(BEFORE_READ, backend.terminal_screen(&rt.session, native)).await {
            Ok(Ok(text)) => Some(Arc::new(screen_of(&text))),
            _ => None,
        };
        let r = backend.launch_agent(&rt.session, &rt.epoch, native, &line, deadline).await;
        let keep = match &r {
            Ok(()) => true,
            Err(e) => e.code == ApiErrorCode::OutcomeUnknown,
        };
        let removed = {
            let mut inner = self.inner.lock().unwrap();
            match inner.launches.get_mut(terminal).filter(|l| l.id == id) {
                Some(l) if keep => {
                    let now = Instant::now();
                    l.typed = true;
                    l.before = before;
                    l.track = Track::new(now, self.cfg.launch_ready_hold);
                    l.next_read = now;
                    l.next_probe = now + self.cfg.bind_interval;
                    false
                }
                Some(_) => inner.launches.remove(terminal).is_some(),
                None => false,
            }
        };
        if let Err(e) = &r {
            info!(terminal = %terminal, launch = %id, code = %e.code, kept = keep, "the agent's command line was not typed for sure");
        }
        if removed {
            self.engine.republish();
        }
        r.map(|()| ManagementResult::Empty)
    }

    /// The launch watcher, forever (see the module docs).
    pub(super) async fn launch_loop(self: Arc<Self>) {
        let mut every = tokio::time::interval(LAUNCH_EVERY);
        every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            every.tick().await;
            self.launch_tick().await;
        }
    }

    /// Reads the terminals of launches that are due, at the same time, and
    /// starts the binding probes that are due (see the module docs).
    pub(super) async fn launch_tick(self: &Arc<Self>) {
        let ids: Vec<TerminalId> = self.inner.lock().unwrap().launches.keys().cloned().collect();
        if ids.is_empty() {
            return;
        }
        // The engine first (its lock is never taken under ours).
        let terms: Vec<(TerminalId, Option<Terminal>)> = ids.into_iter().map(|t| {
            let x = self.engine.terminal(t.as_str());
            (t, x)
        }).collect();
        let now = Instant::now();
        let (gone, due, probes) = {
            let mut inner = self.inner.lock().unwrap();
            let mut gone = false;
            let mut due = Vec::new();
            let mut probes = Vec::new();
            for (t, x) in terms {
                let Some(x) = x.filter(|x| x.lifecycle == Lifecycle::Live) else {
                    gone |= inner.launches.remove(&t).is_some();
                    continue;
                };
                let gated = inner.gates.contains_key(&t);
                let Some(l) = inner.launches.get(&t) else { continue };
                if l.typed && !l.track.state.is_final() && l.next_probe <= now {
                    probes.push((t.clone(), l.id.clone()));
                }
                if l.typed && !l.busy && !gated && !l.track.state.is_final() && l.next_read <= now {
                    due.push((t, l.id.clone(), l.session.clone(), l.native.clone(), x.busy));
                }
            }
            (gone, due, probes)
        };
        if gone {
            self.engine.republish();
        }
        for (t, id) in probes {
            self.probe_launch(&t, &id);
        }
        let mut reads = tokio::task::JoinSet::new();
        for (t, id, session, native, busy) in due {
            let this = self.clone();
            reads.spawn(async move { this.look(&t, &id, &session, &native, busy).await });
        }
        while reads.join_next().await.is_some() {}
    }

    /// The terminals whose binding probes the launch watcher makes (the
    /// binder's round leaves them out): those with a launch that is not
    /// final.
    pub(super) fn probed_by_launch(inner: &Inner) -> std::collections::HashSet<TerminalId> {
        inner.launches.iter().filter(|(_, l)| !l.track.state.is_final()).map(|(t, _)| t.clone()).collect()
    }

    /// Starts a binding probe of launch `id`'s terminal, unless one runs
    /// (the probe that is due then starts at the watcher's next tick after
    /// it). It runs on its own task and publishes what it changed; the
    /// next one is due `bind_interval` after it started.
    fn probe_launch(self: &Arc<Self>, t: &TerminalId, id: &LaunchId) {
        {
            let mut inner = self.inner.lock().unwrap();
            let Some(l) = inner.launches.get_mut(t).filter(|l| l.id == *id && l.typed && !l.probing && !l.track.state.is_final()) else {
                return;
            };
            l.probing = true;
            l.next_probe = Instant::now() + self.cfg.bind_interval;
        }
        let (this, t, id) = (self.clone(), t.clone(), id.clone());
        tokio::spawn(async move {
            let changed = match this.engine.terminal(t.as_str()).filter(|x| x.lifecycle == Lifecycle::Live) {
                Some(x) => this.probe(&x).await,
                None => false,
            };
            if let Some(l) = this.inner.lock().unwrap().launches.get_mut(&t).filter(|l| l.id == id) {
                l.probing = false;
            }
            if changed {
                this.engine.republish();
            }
        });
    }

    /// One read of a launching terminal and what follows from it.
    async fn look(self: &Arc<Self>, t: &TerminalId, id: &LaunchId, session: &str, native: &str, busy: Option<bool>) {
        let backend: Arc<dyn Backend> = self.engine.backend().clone();
        let read = tokio::time::timeout(READ_TIMEOUT, backend.terminal_screen(session, native));
        let front = async {
            match busy {
                Some(b) => Some(b),
                None => tokio::time::timeout(Duration::from_secs(4), backend.terminal_process(session, native))
                    .await
                    .ok()
                    .flatten()
                    .as_ref()
                    .and_then(other_in_front),
            }
        };
        let (read, in_front) = tokio::join!(read, front);
        let now = Instant::now();
        let (step, probe_now) = {
            let mut inner = self.inner.lock().unwrap();
            let Some(l) = inner.launches.get_mut(t).filter(|l| l.id == *id && !l.busy && !l.track.state.is_final()) else {
                return;
            };
            if in_front == Some(true) {
                l.away = true;
            }
            let mut probe_now = false;
            let step = match &read {
                Ok(Ok(text)) => {
                    let screen = screen_of(text);
                    let shell = Shell { command: &l.command, before: l.before.as_deref(), returned: l.away && in_front == Some(false) };
                    let seen = l.def.read(&screen, &shell);
                    // Something new of the agent's own: its session may be
                    // there to bind.
                    if let Some(s) = shown_of(&seen).filter(|s| l.shown != Some(*s)) {
                        l.shown = Some(s);
                        probe_now = true;
                    }
                    match l.track.see(seen, hash_of(&text.text), id.as_str(), now) {
                        // What the unrecognised screen looked like.
                        Step::Set(LaunchState::NeedsTerminal { reason: LaunchReason::ScreenUnknown, .. }) => {
                            Step::Set(l.track.diagnose(ScreenDiagnosis { screen_shape: scr::shape::describe(&screen), agent_version: None }))
                        }
                        step => step,
                    }
                }
                _ => l.track.timed_out(now),
            };
            probe_now |= step == Step::Set(LaunchState::Ready);
            if probe_now {
                l.next_probe = now;
            }
            l.next_read = now + if l.track.state == LaunchState::Starting { LAUNCH_EVERY } else { LAUNCH_SLOW };
            if step == Step::Remove {
                inner.launches.remove(t);
            }
            (step, probe_now)
        };
        if probe_now {
            self.probe_launch(t, id);
        }
        match step {
            Step::Keep => {}
            Step::Set(s) => {
                info!(terminal = %t, launch = %id, state = s.word(), reason = ?match &s { LaunchState::NeedsTerminal { reason, .. } => Some(reason.word()), _ => None }, "launch state");
                if matches!(s, LaunchState::NeedsTerminal { reason: LaunchReason::CommandNotFound, .. }) {
                    // What is installed may have changed.
                    self.launch_probe.notify_one();
                }
                self.engine.republish();
            }
            Step::Remove => {
                info!(terminal = %t, launch = %id, "the agent ended after the user declined; the launch is over");
                self.engine.republish();
            }
            Step::Press(keys) => {
                debug!(terminal = %t, launch = %id, keys = ?keys, "passing a startup screen");
                for k in keys {
                    if backend.launch_input(session, native, AgentInput::Key { key: k }).await.is_err() {
                        break;
                    }
                }
            }
        }
    }

    /// The launch `id` on `terminal` held for an answer or a message: the
    /// terminal's gate taken for `command` (released by
    /// [`AgentService::finish`]), the watcher kept off. `ready`: only a
    /// `ready` launch takes a message; one that needs the terminal for a
    /// screen Yahui does not recognise (`overridable`) is refused as
    /// `screen_unknown` that may be sent anyway, and takes it with `force`.
    fn hold_launch(&self, command: &CommandId, terminal: &TerminalId, id: &LaunchId, ready: bool, force: bool) -> Result<Held, ApiError> {
        let held = {
            let mut inner = self.inner.lock().unwrap();
            let Some(l) = inner.launches.get(terminal).filter(|l| l.id == *id) else {
                return Err(refused(LaunchRefusal::LaunchEnded, "the terminal's launch is over or another one"));
            };
            if ready && l.track.state != LaunchState::Ready {
                match &l.track.state {
                    LaunchState::NeedsTerminal { overridable: true, .. } if force => {}
                    LaunchState::NeedsTerminal { overridable: true, diagnosis, .. } => {
                        return Err(with_diagnosis(
                            message_refusal(unavailable(UnavailableReason::ScreenUnknown, "the agent's screen is not recognised; nothing was typed")),
                            diagnosis.clone(),
                        ));
                    }
                    _ => return Err(unavailable(UnavailableReason::NotReady, "the agent is not at its input box")),
                }
            }
            match inner.gates.get(terminal) {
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
                None => {}
            }
            inner.gates.insert(terminal.clone(), Gate::Command(command.clone()));
            let l = inner.launches.get_mut(terminal).expect("checked above");
            l.busy = true;
            Held { def: l.def, session: l.session.clone(), native: l.native.clone(), command: l.command.clone(), before: l.before.clone() }
        };
        self.engine.republish();
        Ok(held)
    }

    /// The watcher may read again (after an answer or a message).
    fn release_launch(&self, terminal: &TerminalId, id: &LaunchId, f: impl FnOnce(&mut Launch)) {
        let mut inner = self.inner.lock().unwrap();
        if let Some(l) = inner.launches.get_mut(terminal).filter(|l| l.id == *id) {
            l.busy = false;
            l.next_read = Instant::now();
            f(l);
        }
    }

    /// One read of a held launch's terminal, as the adapter reads it.
    async fn read_held(&self, h: &Held) -> Result<LaunchScreen, ApiError> {
        self.read_held_screen(h).await.map(|(s, _)| s)
    }

    /// One read of a held launch's terminal, as the adapter reads it, and
    /// the screen read.
    async fn read_held_screen(&self, h: &Held) -> Result<(LaunchScreen, Screen), ApiError> {
        let backend: Arc<dyn Backend> = self.engine.backend().clone();
        let text = tokio::time::timeout(READ_TIMEOUT, backend.terminal_screen(&h.session, &h.native))
            .await
            .map_err(|_| api(ApiErrorCode::ReaderUnavailable, "the screen read timed out", Retry::Safe))??;
        let shell = Shell { command: &h.command, before: h.before.as_deref(), returned: false };
        let screen = screen_of(&text);
        Ok((h.def.read(&screen, &shell), screen))
    }

    /// Reads until `f` holds for the screen ([`CONFIRM_WAIT`] at most).
    async fn wait_held(&self, h: &Held, f: impl Fn(&LaunchScreen) -> bool) -> bool {
        let deadline = Instant::now() + CONFIRM_WAIT;
        while Instant::now() < deadline {
            tokio::time::sleep(ANSWER_POLL).await;
            if self.read_held(h).await.is_ok_and(|s| f(&s)) {
                return true;
            }
        }
        false
    }

    /// `launch.answer`: as `request.answer` for one option without text
    /// (the screen read, the dialog checked to be the ask, the option
    /// carried out by its form: [`AgentService::carry_out`]); then, for the
    /// exit Yahui adds, the key that ends the agent once the screen shows
    /// what it acts on. The launch is `starting` again after it. A refusal
    /// before the confirming key answered nothing; a lost confirming key is
    /// `outcome_unknown`.
    async fn launch_answer(self: &Arc<Self>, command: &CommandId, terminal: &TerminalId, c: &LaunchAnswer) -> Result<AnswerResult, ApiError> {
        let h = self.hold_launch(command, terminal, &c.launch_id, false, false)?;
        let r = self.answer_held(&h, terminal, c).await;
        self.release_launch(terminal, &c.launch_id, |l| {
            if let Ok((_, declined)) = &r {
                l.track.declined |= *declined;
                l.track.set(LaunchState::Starting, Instant::now());
            }
        });
        if let Ok((a, declined)) = &r {
            info!(terminal = %terminal, launch = %c.launch_id, option = %c.option_id, declined, confirmed = ?a.confirmed, "launch ask answered");
        }
        self.engine.republish();
        r.map(|(a, _)| a)
    }

    async fn answer_held(&self, h: &Held, terminal: &TerminalId, c: &LaunchAnswer) -> Result<(AnswerResult, bool), ApiError> {
        let t = Launching { h, terminal, launch: &c.launch_id };
        let ask = match self.read_held(h).await {
            Ok(LaunchScreen::Ask(a)) => a,
            Ok(LaunchScreen::Unknown { .. }) => return Err(not_sent(NotSentReason::DialogUnreadable, None, "the screen shows nothing Yahui can read")),
            Ok(_) => return Err(not_sent(NotSentReason::RequestGone, None, "the agent no longer asks")),
            Err(_) => return Err(not_sent(NotSentReason::DialogUnreadable, None, "the terminal's screen could not be read")),
        };
        let shown = track::ask_id(c.launch_id.as_str(), &ask.dialog);
        if shown != c.request_id {
            return Err(not_sent(NotSentReason::RequestChanged, Some(shown), "the dialog on the screen is another request"));
        }
        let Some(o) = ask.option(c.option_id.as_str()).cloned() else {
            return Err(not_sent(NotSentReason::OptionGone, None, "no such option on the dialog"));
        };
        // Codex's `⌃c quit` and an agent's own exit are the decline: the
        // shell back ends the launch.
        let declined = o.kind == OptionKind::Decline;
        let mut r = self.carry_out(&t, ask.dialog, o.act.choose).await?;
        if let Some(then) = o.act.then {
            // The key that ends the agent, once the screen shows what it acts on.
            let there = match then.after {
                After::InputBox => {
                    self.wait_held(h, |s| matches!(s, LaunchScreen::Ready { input: Some(InputBox::Empty | InputBox::Unreadable) })).await
                }
            };
            r.confirmed = Some(there && t.input(self, AgentInput::Key { key: then.key }).await.is_ok());
        }
        Ok((r, declined))
    }

    /// `launch.send`: as `prompt.submit` for text alone: the text checked,
    /// the gate, the screen checked to show the agent's input box free,
    /// then the text and the submit key once. Sent anyway (`force`, 03.03
    /// §9 "Send anyway"): also to a launch that needs the terminal for a
    /// screen Yahui does not recognise, and without the screen check; a
    /// refusal on Yahui's own reading says it may be sent anyway.
    async fn launch_send(self: &Arc<Self>, command: &CommandId, terminal: &TerminalId, c: &LaunchSend) -> Result<(), ApiError> {
        let def = {
            let inner = self.inner.lock().unwrap();
            inner.launches.get(terminal).filter(|l| l.id == c.launch_id).map(|l| l.def)
        }
        .ok_or_else(|| refused(LaunchRefusal::LaunchEnded, "the terminal's launch is over or another one"))?;
        let Some(input_def) = def.agent.input else {
            return Err(refusal(ApiErrorCode::CommandNotSupported, &TextRefusal::DeliveryUnsupported.word(), "Yahui does not type into this agent"));
        };
        let text = yahui_agents::input::prepare_prompt(input_def, &c.text).map_err(|r| refusal(invalid_input(), &r.word(), "the text cannot be typed as a message"))?;
        let h = self.hold_launch(command, terminal, &c.launch_id, true, c.force)?;
        let r = async {
            let checked: Result<(), ApiError> = match self.read_held_screen(&h).await {
                Ok((LaunchScreen::Ready { input: Some(InputBox::Empty | InputBox::Unreadable) }, _)) => Ok(()),
                Ok((LaunchScreen::Ready { input: Some(InputBox::Draft) }, _)) => Err(message_refusal(refusal(
                    ApiErrorCode::DraftConflict,
                    &UnavailableReason::DraftPresent.word(),
                    "the agent's input box holds a draft; sending would merge with it",
                ))),
                Ok((LaunchScreen::Ready { input: None }, _)) => Err(message_refusal(unavailable(UnavailableReason::MenuOpen, "a menu is open over the agent's input box"))),
                Ok((LaunchScreen::Ask(_), _)) => Err(unavailable(UnavailableReason::RequestPending, "the agent asks; answer it first")),
                // Nothing of the agent's own recognised (a screen the
                // readers do not know, or one that still looks like the
                // start): Yahui's reading, which may be sent anyway.
                Ok((LaunchScreen::Unknown { .. } | LaunchScreen::Starting, screen)) => Err(with_diagnosis(
                    message_refusal(unavailable(UnavailableReason::ScreenUnknown, "the agent's screen is not recognised; nothing was typed")),
                    Some(ScreenDiagnosis { screen_shape: scr::shape::describe(&screen), agent_version: None }),
                )),
                Err(_) => Err(message_refusal(unavailable(UnavailableReason::ScreenUnknown, "the agent's screen could not be read; nothing was typed"))),
                // A screen passed by keys, a sign-in or setup screen, the
                // shell back: never typed into, also with force.
                Ok(_) => Err(unavailable(UnavailableReason::NotReady, "the agent is not at its input box")),
            };
            match checked {
                Ok(()) => {}
                Err(e) if c.force && may_send_anyway(&e) => {
                    debug!(terminal = %terminal, launch = %c.launch_id, reason = ?e.details.as_ref().and_then(|d| d.get(REFUSAL_REASON)), "sent anyway past the screen check");
                }
                Err(e) => return Err(e),
            }
            let backend: Arc<dyn Backend> = self.engine.backend().clone();
            backend.launch_input(&h.session, &h.native, AgentInput::Prompt { text, submit_key: input_def.submit_key }).await
        }
        .await;
        self.release_launch(terminal, &c.launch_id, |_| {});
        if r.is_ok() {
            info!(terminal = %terminal, launch = %c.launch_id, "message typed into a starting agent");
        }
        r
    }

    /// `Terminal.launch` as the catalog carries it (under the engine lock,
    /// with the service's lock held). The launch goes when the binder bound
    /// the agent's session (a binding token the terminal did not have at
    /// the launch): in the very catalog change that binds it.
    pub(super) fn decorate_launch(inner: &mut Inner, t: &mut Terminal) {
        let Some(l) = inner.launches.get(&t.id) else { return };
        let token = inner.bindings.get(&t.id).and_then(|b| b.token.clone());
        if token.is_some() && token != l.token_at_launch {
            info!(terminal = %t.id, launch = %l.id, "the started agent's session is bound; the launch is over");
            inner.launches.remove(&t.id);
            return;
        }
        if t.lifecycle != Lifecycle::Live {
            inner.launches.remove(&t.id);
            return;
        }
        t.launch = Some(TerminalLaunch { id: l.id.clone(), agent: l.def.kind().to_owned(), state: l.track.state.clone() });
    }
}

#[cfg(test)]
mod tests {
    //! The launch through the service with the fake backend (no process
    //! is started): the screens are the fake's, the readers the adapters'.
    use super::*;
    use crate::engine::EngineConfig;
    use crate::fake::FakeBackend;
    use crate::ids::IdDeriver;
    use serde_json::json;

    struct World {
        _dir: tempfile::TempDir,
        fb: Arc<FakeBackend>,
        engine: Arc<Engine>,
        svc: Arc<AgentService>,
    }

    const PROMPT: &str = "user@machine-a app %";

    /// The command line a Claude Code launch types (its launch definition).
    fn claude_command(yolo: bool) -> String {
        adapter::definition("claude").unwrap().line(yolo).command
    }

    async fn world() -> World {
        world_with(Duration::from_millis(200)).await
    }

    /// The world with `hold` as the launches' ready hold.
    async fn world_with(hold: Duration) -> World {
        world_cfg(hold, AgentConfig::default().bind_interval).await
    }

    /// The world with `hold` as the launches' ready hold and `bind` as the
    /// binder's period.
    async fn world_cfg(hold: Duration, bind: Duration) -> World {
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
        tokio::spawn(engine.clone().run());
        let cfg = AgentConfig { env: Some(Env::from_home(dir.path())), launch_ready_hold: hold, bind_interval: bind, ..AgentConfig::default() };
        let svc = AgentService::new(engine.clone(), cfg);
        engine.set_launchers(["claude", "codex"].iter().map(|k| adapter::definition(k).unwrap().launcher()).collect());
        World { _dir: dir, fb, engine, svc }
    }

    impl World {
        fn ctl(&self, method: &str, mut p: serde_json::Value) {
            p["session"] = json!("main");
            p["terminal_id"] = json!("term-1");
            self.fb.control(method, &p).unwrap().unwrap();
        }
        fn screen(&self, text: &str, after: Option<&str>) {
            let mut p = json!({"text": text});
            if let Some(a) = after {
                p["after"] = json!(a);
            }
            self.ctl("fake.set_screen", p);
        }
        fn fake_screen(&self) -> String {
            let w = self.fb.world();
            w.sessions["main"].terminals.iter().find(|t| t.id == "term-1").unwrap().screen.clone().unwrap_or_default()
        }
        /// The published terminal `term-1` of session `main`.
        async fn term(&self) -> Terminal {
            for _ in 0..100 {
                let found = self.engine.snapshot().terminals.into_iter().find(|t| {
                    self.engine.locate(IdKind::Terminal, t.id.as_str()).is_some_and(|(rv, n)| rv.session == "main" && n == "term-1")
                });
                if let Some(t) = found {
                    return t;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            panic!("no term-1");
        }
        fn rt(&self) -> RuntimeView {
            let snap = self.engine.snapshot();
            snap.runtimes.iter().find_map(|r| self.engine.runtime_view(r.id.as_str()).filter(|v| v.session == "main")).unwrap()
        }
        async fn public(&self) -> TerminalId {
            self.term().await.id
        }
        /// Refreshes the catalog and waits until `f` holds for term-1.
        async fn until(&self, what: &str, f: impl Fn(&Terminal) -> bool) -> Terminal {
            for _ in 0..300 {
                self.engine.refresh_all().await;
                let t = self.term().await;
                if f(&t) {
                    return t;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            panic!("{what}: {:?}", self.term().await.launch);
        }
        async fn launch(&self, n: u32, agent: &str, yolo: bool) -> Result<ManagementResult, ApiError> {
            self.launch_by(n, agent, yolo, Instant::now() + Duration::from_secs(5)).await
        }
        /// A launch whose command's deadline is `deadline`.
        async fn launch_by(&self, n: u32, agent: &str, yolo: bool, deadline: Instant) -> Result<ManagementResult, ApiError> {
            let t = self.public().await;
            let c = ManagementCommand::AgentLaunch(AgentLaunch { terminal_id: TerminalId::from("term-1"), agent: agent.into(), yolo });
            self.svc.launch_command(&CommandId::from(format!("cmd-{n}")), &self.rt(), &t, &c, deadline).await
        }
        /// One round of the watcher: every launch read now.
        async fn tick(&self) {
            self.engine.refresh_all().await;
            {
                let mut inner = self.svc.inner.lock().unwrap();
                for l in inner.launches.values_mut() {
                    l.next_read = Instant::now();
                }
            }
            self.svc.launch_tick().await;
        }
        /// Runs the watcher until `f` holds for term-1's launch.
        async fn watch(&self, what: &str, f: impl Fn(Option<&TerminalLaunch>) -> bool) -> Option<TerminalLaunch> {
            for _ in 0..100 {
                self.tick().await;
                let t = self.term().await;
                if f(t.launch.as_ref()) {
                    return t.launch;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            panic!("{what}: {:?}", self.term().await.launch);
        }
        fn keys(&self) -> Vec<String> {
            self.fb.world().input_log.iter().map(|e| if e.kind == "key" { e.key.clone() } else { format!("{}:{}", e.kind, e.text.clone().unwrap_or_default()) }).collect()
        }
        /// Every other terminal's process lookup takes `d`: the binder's
        /// round over the six other live terminals takes six times that.
        fn slow_others(&self, d: Duration) {
            for (s, sw) in self.fb.world().sessions {
                for t in sw.terminals.iter().filter(|t| !(s == "main" && t.id == "term-1")) {
                    let p = json!({"session": s, "terminal_id": t.id, "ms": d.as_millis() as u64});
                    self.fb.control("fake.process_delay", &p).unwrap().unwrap();
                }
            }
        }
        /// The started agent runs (a real process stands in for it) and
        /// the backend names it and reports its session, as Herdr's
        /// integration does: its binding can be proved from now on.
        fn agent_runs(&self) -> std::process::Child {
            let agent = std::process::Command::new("sleep").arg("60").spawn().unwrap();
            self.ctl(
                "fake.set_terminal",
                json!({"agent": "claude", "pid": agent.id(), "reported": {"agent": "claude", "kind": "id", "value": "11111111-2222-3333-4444-555555555555"}}),
            );
            agent
        }
        /// Waits until `f` holds for term-1 as published (at most
        /// `limit`); the time since `from`.
        async fn within(&self, what: &str, from: Instant, limit: Duration, f: impl Fn(&Terminal) -> bool) -> Duration {
            while from.elapsed() < limit {
                if f(&self.term().await) {
                    return from.elapsed();
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            panic!("{what}: not within {limit:?}: {:?}", self.term().await.launch);
        }
    }

    fn bound(t: &Terminal) -> bool {
        matches!(t.chat_binding, ChatBinding::Bound { .. }) && t.launch.is_none()
    }

    /// Claude Code's folder trust and its empty input box, as the adapters'
    /// screen fixtures have them.
    fn claude_trust() -> String {
        include_str!("../../yahui-agents/tests/fixtures/screens/claude/folder-trust.txt").to_owned()
    }

    fn claude_idle() -> String {
        include_str!("../../yahui-agents/tests/fixtures/screens/claude/idle-empty.txt").to_owned()
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_launch_is_refused_for_what_it_cannot_start() {
        let w = world().await;
        let code = |r: Result<ManagementResult, ApiError>| r.unwrap_err().details.unwrap()["reason"].as_str().unwrap().to_owned();
        // Not installed here (the probe did not find it).
        assert_eq!(code(w.launch(1, "pi", false).await), "agent_unknown");
        assert_eq!(code(w.launch(2, "nonsense", false).await), "agent_unknown");
        assert!(w.fb.world().exec_log.iter().all(|e| e.kind != "agent.launch"), "nothing typed");
        assert!(w.term().await.launch.is_none(), "a refused launch leaves nothing");
    }

    /// A program in the terminal's foreground as the catalog has it (the
    /// backend's report as last read): the launch reads the terminal again
    /// until the command's deadline (02.06 `terminal_busy`). Not back by
    /// then: refused, nothing typed, nothing left. The shell back
    /// meanwhile: typed.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_busy_terminal_is_read_again_until_the_deadline() {
        let w = world().await;
        w.screen(PROMPT, None);
        w.ctl("fake.set_terminal", json!({"busy": true}));
        w.until("busy", |t| t.busy == Some(true)).await;
        let from = Instant::now();
        let e = w.launch_by(1, "claude", false, from + Duration::from_secs(1)).await.unwrap_err();
        let waited = from.elapsed();
        assert_eq!(e.details.unwrap()["reason"], "terminal_busy");
        assert!(waited >= Duration::from_secs(1) - IDLE_RETRY, "refused after {waited:?}");
        assert!(w.fb.world().exec_log.iter().all(|e| e.kind != "agent.launch"), "nothing typed");
        assert!(w.term().await.launch.is_none(), "a refused launch leaves nothing");

        let (r, ()) = tokio::join!(w.launch(2, "claude", false), async {
            tokio::time::sleep(Duration::from_millis(300)).await;
            w.ctl("fake.set_terminal", json!({"busy": false}));
        });
        r.expect("typed once the shell is back");
        assert_eq!(w.fake_screen(), format!("{PROMPT} {}", claude_command(false)), "typed after the prompt");
        assert_eq!(w.term().await.launch.unwrap().state, LaunchState::Starting);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn starting_asking_starting_ready_then_bound() {
        let w = world().await;
        w.screen(PROMPT, None);
        w.launch(1, "claude", true).await.expect("typed");
        let log = w.fb.world().exec_log;
        let e = log.iter().find(|e| e.kind == "agent.launch").unwrap();
        assert_eq!(e.input["command"], claude_command(true));
        assert_eq!(w.fake_screen(), format!("{PROMPT} {}", claude_command(true)), "typed after the prompt");
        let l = w.term().await.launch.expect("starting at once");
        assert_eq!((l.agent.as_str(), l.state.word()), ("claude", "starting"));
        assert!(l.id.as_str().starts_with("ln_"));
        // A second launch while this one is not final (its agent is the
        // program in the foreground now).
        w.until("busy", |t| t.busy == Some(true)).await;
        let r = w.launch(2, "claude", false).await.unwrap_err();
        assert_eq!(r.details.unwrap()["reason"], "launch_active");

        // The trust dialog: asking, with the agent's own exit as the decline.
        w.screen(&claude_trust(), Some(""));
        let l = w.watch("asking", |l| l.is_some_and(|l| l.state.word() == "asking")).await.unwrap();
        let LaunchState::Asking { ask } = &l.state else { unreachable!() };
        assert_eq!(ask.kind, RequestKind::Trust);
        let opts: Vec<(&str, &str)> = ask.options.iter().map(|o| (o.id.as_str(), o.kind.as_str())).collect();
        assert_eq!(opts.iter().filter(|o| o.1 == "decline").count(), 1, "{opts:?}");
        let yes = ask.options.iter().find(|o| o.kind != OptionKind::Decline).unwrap().id.clone();

        // A stale launch id or request id answers nothing.
        let t = w.public().await;
        let answer = |launch: &str, request: &str, option: &str| ManagementCommand::LaunchAnswer(LaunchAnswer {
            terminal_id: TerminalId::from("term-1"),
            launch_id: LaunchId::from(launch),
            request_id: RequestId::from(request),
            option_id: OptionId::from(option),
        });
        let r = w.svc.launch_command(&CommandId::from("a-0"), &w.rt(), &t, &answer("ln_other", ask.id.as_str(), yes.as_str()), Instant::now()).await.unwrap_err();
        assert_eq!(r.details.unwrap()["reason"], "launch_ended");
        let r = w.svc.launch_command(&CommandId::from("a-1"), &w.rt(), &t, &answer(l.id.as_str(), "rq_other", yes.as_str()), Instant::now()).await.unwrap_err();
        assert_eq!(r.details.unwrap()["reason"], "request_changed");
        w.svc.finish(&t, &CommandId::from("a-1"), Delivered::Settled);
        assert!(w.keys().is_empty(), "nothing pressed: {:?}", w.keys());

        // Answered: the arrow, the selection checked, Enter; starting again.
        let r = w.svc.launch_command(&CommandId::from("a-2"), &w.rt(), &t, &answer(l.id.as_str(), ask.id.as_str(), yes.as_str()), Instant::now()).await;
        w.svc.finish(&t, &CommandId::from("a-2"), Delivered::Settled);
        let Ok(ManagementResult::LaunchAnswered(a)) = r else { panic!("{r:?}") };
        assert_eq!(a.confirmed, Some(true));
        assert_eq!(w.keys(), ["down", "enter"]);
        assert_eq!(w.term().await.launch.unwrap().state.word(), "starting");

        // The input box: ready; a message goes in.
        w.screen(&claude_idle(), None);
        let l = w.watch("ready", |l| l.is_some_and(|l| l.state == LaunchState::Ready)).await.unwrap();
        let send = ManagementCommand::LaunchSend(LaunchSend { terminal_id: TerminalId::from("term-1"), launch_id: l.id.clone(), text: "hello".into(), force: false });
        w.svc.launch_command(&CommandId::from("s-1"), &w.rt(), &t, &send, Instant::now()).await.expect("typed");
        w.svc.finish(&t, &CommandId::from("s-1"), Delivered::Settled);
        assert_eq!(w.keys().last().unwrap(), "prompt:hello");

        // The binder binds the agent's session: the launch goes in the same change.
        {
            let mut inner = w.svc.inner.lock().unwrap();
            let def = agents::find("claude").unwrap();
            inner.bindings.insert(
                t.clone(),
                Bind {
                    agent: def,
                    process: None,
                    conversation: Some(ConversationId::from("c_1")),
                    token: Some(BindingToken::from("b_1")),
                    reason: "test",
                    revision: 1,
                    observed_at: String::new(),
                    moved: None,
                    // Identified by the source (the fake names no agent).
                    detected: true,
                    status: None,
                    times: Default::default(),
                    shell_seen: None,
                },
            );
        }
        w.engine.republish();
        let after = w.term().await;
        assert!(after.launch.is_none(), "{:?}", after.launch);
        assert!(matches!(after.chat_binding, ChatBinding::Bound { .. }));
        assert!(w.svc.inner.lock().unwrap().launches.is_empty());
    }

    /// An input box before a startup dialog that the adapter does not know
    /// to be temporary (Codex's ready box stands in; its real startup
    /// composer the adapter reads as `starting`): while the box has not
    /// held for the ready hold the launch stays `starting`, a waiting
    /// message is refused `not_ready` (nothing typed), and the dialog makes
    /// the launch `asking`.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_input_box_before_the_trust_dialog_is_not_ready() {
        let w = world_with(Duration::from_secs(30)).await;
        w.screen(PROMPT, None);
        w.launch(1, "codex", false).await.expect("typed");
        w.screen(include_str!("../../yahui-agents/tests/fixtures/screens/codex/idle-empty.ansi"), None);
        for _ in 0..5 {
            w.tick().await;
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let l = w.term().await.launch.unwrap();
        assert_eq!(l.state.word(), "starting");
        let t = w.public().await;
        let send = ManagementCommand::LaunchSend(LaunchSend { terminal_id: TerminalId::from("term-1"), launch_id: l.id.clone(), text: "hello".into(), force: false });
        let r = w.svc.launch_command(&CommandId::from("s-1"), &w.rt(), &t, &send, Instant::now()).await.unwrap_err();
        assert_eq!(r.details.unwrap()["reason"], "not_ready");
        assert!(w.keys().is_empty(), "nothing typed: {:?}", w.keys());

        w.screen(include_str!("../../yahui-agents/tests/fixtures/screens/codex/v177-folder-trust.ansi"), None);
        let l = w.watch("asking", |l| l.is_some_and(|l| l.state.word() == "asking")).await.unwrap();
        let LaunchState::Asking { ask } = &l.state else { unreachable!() };
        assert_eq!(ask.kind, RequestKind::Trust);
    }

    /// Send anyway at launch (03.03 §9): a screen the launch reader does
    /// not know, unchanged for the wait, makes the launch `needs_terminal`
    /// `screen_unknown` with `overridable` and the screen's shape; a waiting
    /// message is refused `screen_unknown` that may be sent anyway, and
    /// with `force` it is typed. A sign-in screen takes nothing, even with
    /// `force`. Before: `overridable` false, no shape, and refused
    /// `not_ready` with or without `force`.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_launch_on_an_unknown_screen_takes_a_message_sent_anyway() {
        let w = world().await;
        w.screen(PROMPT, None);
        w.launch(1, "claude", false).await.expect("typed");
        w.screen(&format!("{PROMPT} {}\n  Something new 9.9\n\n  >> not a box we know\n", claude_command(false)), None);
        let t0 = Instant::now();
        let l = loop {
            w.tick().await;
            let l = w.term().await.launch.unwrap();
            if l.state.word() == "needs_terminal" {
                break l;
            }
            assert!(t0.elapsed() < track::UNKNOWN_LIMIT * 3, "{l:?}");
            tokio::time::sleep(Duration::from_millis(100)).await;
        };
        let LaunchState::NeedsTerminal { reason, overridable, diagnosis, .. } = &l.state else { unreachable!() };
        assert_eq!((*reason, *overridable), (LaunchReason::ScreenUnknown, true));
        assert_eq!(diagnosis.as_ref().unwrap().screen_shape, "text / text / blank / text(>)");

        let t = w.public().await;
        let send = |force: bool| ManagementCommand::LaunchSend(LaunchSend { terminal_id: TerminalId::from("term-1"), launch_id: l.id.clone(), text: "hello".into(), force });
        let e = w.svc.launch_command(&CommandId::from("s-1"), &w.rt(), &t, &send(false), Instant::now()).await.unwrap_err();
        let d = e.details.clone().unwrap();
        assert_eq!((d["reason"].as_str(), d["overridable"].as_bool()), (Some("screen_unknown"), Some(true)), "{e:?}");
        assert!(d["diagnosis"]["screen_shape"].is_string(), "{e:?}");
        assert!(w.keys().is_empty(), "nothing typed: {:?}", w.keys());
        w.svc.launch_command(&CommandId::from("s-2"), &w.rt(), &t, &send(true), Instant::now()).await.expect("typed");
        w.svc.finish(&t, &CommandId::from("s-2"), Delivered::Settled);
        assert_eq!(w.keys(), ["prompt:hello"]);

        // A sign-in screen (not overridable): nothing, even with force.
        {
            let mut inner = w.svc.inner.lock().unwrap();
            let l = inner.launches.get_mut(&t).unwrap();
            l.track.set(LaunchState::NeedsTerminal { reason: LaunchReason::SignedOut, detail: None, overridable: false, diagnosis: None }, Instant::now());
        }
        let e = w.svc.launch_command(&CommandId::from("s-3"), &w.rt(), &t, &send(true), Instant::now()).await.unwrap_err();
        let d = e.details.unwrap();
        assert_eq!((d["reason"].as_str(), d.get("overridable")), (Some("not_ready"), None));
        assert_eq!(w.keys(), ["prompt:hello"], "nothing more typed");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_declined_ask_ends_the_launch_when_the_shell_is_back() {
        let w = world().await;
        w.screen(PROMPT, None);
        w.launch(1, "claude", false).await.expect("typed");
        let shell_back = format!("{PROMPT} {}\n{PROMPT}", claude_command(false));
        w.screen(&claude_trust(), Some(&shell_back));
        let l = w.watch("asking", |l| l.is_some_and(|l| l.state.word() == "asking")).await.unwrap();
        let LaunchState::Asking { ask } = &l.state else { unreachable!() };
        let no = ask.options.iter().find(|o| o.kind == OptionKind::Decline).unwrap().id.clone();
        let t = w.public().await;
        let c = ManagementCommand::LaunchAnswer(LaunchAnswer { terminal_id: TerminalId::from("term-1"), launch_id: l.id.clone(), request_id: ask.id.clone(), option_id: no });
        let r = w.svc.launch_command(&CommandId::from("a-1"), &w.rt(), &t, &c, Instant::now()).await;
        w.svc.finish(&t, &CommandId::from("a-1"), Delivered::Settled);
        assert!(r.is_ok(), "{r:?}");
        assert_eq!(w.keys(), ["enter"], "the exit is selected already");
        // The shell is back in the foreground: the launch is removed, not agent_exited.
        w.ctl("fake.set_terminal", json!({"busy": false}));
        w.watch("removed", |l| l.is_none()).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_command_not_found_is_final_until_replaced() {
        let w = world().await;
        w.screen(PROMPT, None);
        w.launch(1, "codex", false).await.expect("typed");
        let cmd = "codex -c check_for_update_on_startup=false";
        w.screen(&format!("{PROMPT} {cmd}\nzsh: command not found: codex\n{PROMPT}"), None);
        w.ctl("fake.set_terminal", json!({"busy": false}));
        let l = w.watch("not found", |l| l.is_some_and(|l| l.state.is_final())).await.unwrap();
        assert_eq!(
            l.state,
            LaunchState::NeedsTerminal { reason: LaunchReason::CommandNotFound, detail: Some("zsh: command not found: codex".into()), overridable: false, diagnosis: None }
        );
        // A new launch replaces a final one. The screen alone made the
        // launch final; the published `busy` may still be the agent's.
        w.screen(PROMPT, None);
        w.launch(2, "codex", false).await.expect("typed again");
        let l2 = w.term().await.launch.unwrap();
        assert_ne!(l2.id, l.id);
        assert_eq!(l2.state, LaunchState::Starting);
    }

    // Codex's trust prompts and hooks views at launch (`launch.answer`):
    // each option with exactly the keys its form states.

    use crate::agent::screen::codex_hooks as hooks;

    impl World {
        /// Codex launched: its line typed at the shell's prompt.
        async fn codex(&self) {
            self.screen(PROMPT, None);
            self.launch(1, "codex", false).await.expect("typed");
        }

        /// The launch's ask titled `title` once the fake shows `screen`
        /// (`fake.set_screen`'s fields).
        async fn asks(&self, screen: serde_json::Value, title: &str) -> (LaunchId, Request) {
            self.ctl("fake.set_screen", screen);
            let l = self.watch(title, |l| l.is_some_and(|l| matches!(&l.state, LaunchState::Asking { ask } if ask.title.as_deref() == Some(title)))).await.unwrap();
            let LaunchState::Asking { ask } = l.state else { unreachable!() };
            (l.id, ask)
        }

        /// `launch.answer` with `option` for `ask` of `launch`.
        async fn answer(&self, n: u32, launch: &LaunchId, ask: &RequestId, option: &str) -> Result<AnswerResult, ApiError> {
            let t = self.public().await;
            let cmd = CommandId::from(format!("a-{n}"));
            let c = ManagementCommand::LaunchAnswer(LaunchAnswer {
                terminal_id: TerminalId::from("term-1"),
                launch_id: launch.clone(),
                request_id: ask.clone(),
                option_id: OptionId::from(option),
            });
            let r = self.svc.launch_command(&cmd, &self.rt(), &t, &c, Instant::now()).await;
            self.svc.finish(&t, &cmd, Delivered::Settled);
            r.map(|r| match r {
                ManagementResult::LaunchAnswered(a) => a,
                other => panic!("{other:?}"),
            })
        }
    }

    /// The options a request offers: (id, kind).
    fn offered(r: &Request) -> Vec<(String, String)> {
        r.options.iter().map(|o| (o.id.as_str().to_owned(), o.kind.as_str().to_owned())).collect()
    }

    fn pairs(p: &[(&str, &str)]) -> Vec<(String, String)> {
        p.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }

    /// The id of the ask Codex's screen `text` is for `launch`.
    fn codex_ask(launch: &LaunchId, text: &str) -> RequestId {
        let ScreenState::Dialog { dialog } = scr::codex::read(&Screen::from_text(text)) else { panic!("not a dialog") };
        track::ask_id(launch.as_str(), &dialog)
    }

    /// Codex 0.177's hook prompt at launch: a trust ask whose rows are each
    /// answered by the arrows to it and Enter (the cursor on the first).
    /// A pin: rows were answered so before.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn hooks_prompt_is_asked_and_each_option_presses_its_keys() {
        let w = world().await;
        w.codex().await;
        for (n, (option, keys)) in [("o1", vec!["enter"]), ("o2", vec!["down", "enter"]), ("o3", vec!["down", "down", "enter"])].into_iter().enumerate() {
            let (launch, ask) = w.asks(json!({"text": hooks::prompt(0), "after": ""}), "Hooks need review").await;
            assert_eq!(offered(&ask), pairs(&[("o1", "open"), ("o2", "allow_always"), ("o3", "skip")]));
            let before = w.keys().len();
            let a = w.answer(n as u32, &launch, &ask.id, option).await.unwrap();
            assert_eq!((a.outcome, a.confirmed), (AnswerOutcome::Sent, Some(true)), "{option}");
            assert_eq!(w.keys()[before..], keys, "{option}");
        }
    }

    /// "Review hooks" before the session is bound: Enter, then the hooks
    /// list is the launch's ask. Once the binder binds Codex's session the
    /// launch is over, and the conversation's request is the same list:
    /// the same options under the same ids and kinds (the rows to review,
    /// Show more, the legend's keys; the other rows not offered). Before:
    /// the conversation offered every row, the scroll and the keys as rows
    /// `o1` to `o11`.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn review_hooks_hands_over_to_the_conversation_request() {
        let w = world().await;
        w.codex().await;
        let (launch, ask) = w.asks(json!({"text": hooks::prompt(0), "after": hooks::list(0, 5)}), "Hooks need review").await;
        let a = w.answer(1, &launch, &ask.id, "o1").await.unwrap();
        assert_eq!((a.confirmed, w.keys()), (Some(true), vec!["enter".to_owned()]));
        let l = w.watch("the list", |l| l.is_some_and(|l| matches!(&l.state, LaunchState::Asking { ask } if ask.title.as_deref() == Some("Hooks")))).await.unwrap();
        let LaunchState::Asking { ask: list } = l.state else { unreachable!() };
        let want = pairs(&[("o6", "open"), ("o8", "open"), ("more", "open"), ("t", "allow_always"), ("esc", "skip")]);
        assert_eq!(offered(&list), want);

        // The binder binds Codex's session; it waits in the list.
        w.ctl("fake.set_terminal", json!({"agent": "codex", "status": "blocked"}));
        w.engine.refresh_all().await;
        let t = w.public().await;
        {
            let mut inner = w.svc.inner.lock().unwrap();
            let def = agents::find("codex").unwrap();
            inner.bindings.insert(
                t.clone(),
                Bind {
                    agent: def,
                    process: None,
                    conversation: Some(ConversationId::from("c_1")),
                    token: Some(BindingToken::from("b_1")),
                    reason: "test",
                    revision: 1,
                    observed_at: String::new(),
                    moved: None,
                    detected: false,
                    status: None,
                    times: Default::default(),
                    shell_seen: None,
                },
            );
            inner.convs.insert(
                ConversationId::from("c_1"),
                Conv { agent: def, session_id: "s1".into(), path: None, parent: None, terminal: Some(t.clone()), binding: Some(BindingToken::from("b_1")), reader: None, turn_runs: false, signed_out: false },
            );
        }
        w.engine.republish();
        assert!(w.term().await.launch.is_none(), "the launch ends at binding");
        let p: AgentWatchParams = serde_json::from_value(json!({"machine_id": "m_t", "conversation_id": "c_1"})).unwrap();
        let (res, _q) = w.svc.watch(p, Arc::new(Notify::new()), false).await.unwrap();
        let live = res.snapshot.live.expect("live");
        let [req] = live.requests.as_slice() else { panic!("{:?}", live.requests) };
        assert_eq!((req.kind.clone(), req.title.as_deref(), req.unavailable), (RequestKind::Trust, Some("Hooks"), None));
        assert_eq!(offered(req), want);
        assert_eq!(req.options, list.options, "the options as at launch");
        assert_eq!(req.message.as_ref().and_then(|b| b.text.clone()), list.message.as_ref().and_then(|b| b.text.clone()));
    }

    /// At launch, the hooks views' options by their forms: a key option
    /// presses its key wherever the cursor is (`t` Trust all, `esc` Back),
    /// a row of one event's hooks is selected by the arrow alone (its
    /// details show; no Enter), a row of the list by the arrows and Enter.
    /// Before: the arrows to the key option's place in the list, then
    /// `selection_not_confirmed`; the selection's arrow, then
    /// `request_changed`.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn at_launch_a_key_option_presses_its_key_and_a_select_row_moves_only() {
        let w = world().await;
        w.codex().await;
        // (screen, what its keys show, its title, option, the keys pressed)
        let cases = [
            (hooks::list(0, 5), json!([{"key": "t", "text": hooks::list_trusted()}]), "Hooks", "t", vec!["t"]),
            (hooks::view(0), json!([{"key": "esc", "text": hooks::list(0, 5)}]), "SessionStart hooks", "esc", vec!["esc"]),
            (hooks::view(0), json!([{"key": "down", "text": hooks::view(1)}]), "SessionStart hooks", "o2", vec!["down"]),
            (
                hooks::list(0, 5),
                json!([{"key": "down", "text": hooks::list(0, 6)}, {"key": "down", "text": hooks::list(0, 7)}, {"key": "enter", "text": hooks::view(0)}]),
                "Hooks",
                "o8",
                vec!["down", "down", "enter"],
            ),
        ];
        for (n, (screen, on_key, title, option, keys)) in cases.into_iter().enumerate() {
            let (launch, ask) = w.asks(json!({"text": screen, "on_key": on_key}), title).await;
            let before = w.keys().len();
            let a = w.answer(n as u32, &launch, &ask.id, option).await.unwrap();
            assert_eq!((a.outcome, a.confirmed), (AnswerOutcome::Sent, Some(true)), "{option}");
            assert_eq!(w.keys()[before..], keys, "{option}");
        }
    }

    /// Show more at launch walks the list down until a row to review that
    /// was not in view shows (five rows down); a list that does not move:
    /// one arrow, then `selection_not_confirmed`. Before: the arrows to the
    /// option's place, then `request_changed` (the list had scrolled).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn at_launch_show_more_walks_to_the_next_row_to_review() {
        let w = world().await;
        w.codex().await;
        let downs: Vec<serde_json::Value> = [(0, 6), (0, 7), (1, 8), (2, 9), (3, 10)].iter().map(|&(top, at)| json!({"key": "down", "text": hooks::list(top, at)})).collect();
        let (launch, ask) = w.asks(json!({"text": hooks::list(0, 5), "on_key": downs}), "Hooks").await;
        let a = w.answer(1, &launch, &ask.id, "more").await.unwrap();
        assert_eq!((a.outcome, a.confirmed), (AnswerOutcome::Sent, Some(true)));
        assert_eq!(w.keys(), ["down"; 5]);
        assert_eq!(w.fake_screen(), hooks::list(3, 10), "Stop in view");

        let (launch, ask) = w.asks(json!({"text": hooks::list(0, 5), "on_key": []}), "Hooks").await;
        let e = w.answer(2, &launch, &ask.id, "more").await.unwrap_err();
        assert_eq!(e.details.unwrap()["reason"], "selection_not_confirmed");
        assert_eq!(w.keys(), ["down"; 6]);
    }

    /// Codex 0.177's folder trust names its own way out: `⌃c quit`, the
    /// ask's decline, presses Ctrl+C and nothing else; the shell back, the
    /// launch is removed (not `agent_exited`). Before: the arrows to the
    /// option's place, then `selection_not_confirmed`.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn codex_quit_declines_and_the_returned_shell_removes_the_launch() {
        let w = world().await;
        w.codex().await;
        let line = adapter::definition("codex").unwrap().line(false).command;
        let shell_back = format!("{PROMPT} {line}\n{PROMPT}");
        let screen = json!({"text": hooks::fixture("v177-folder-trust.ansi"), "on_key": [{"key": "ctrl+c", "text": shell_back}]});
        let (launch, ask) = w.asks(screen, "Folder access").await;
        assert_eq!(offered(&ask), pairs(&[("o1", "allow_always"), ("ctrl+c", "decline")]));
        let a = w.answer(1, &launch, &ask.id, "ctrl+c").await.unwrap();
        assert_eq!((a.outcome, a.confirmed), (AnswerOutcome::Sent, Some(true)));
        assert_eq!(w.keys(), ["ctrl+c"]);
        w.ctl("fake.set_terminal", json!({"busy": false}));
        w.watch("removed", |l| l.is_none()).await;
    }

    /// An answer for a view the screen no longer shows presses nothing:
    /// `request_changed`, naming the ask shown now. A view that changes
    /// under a selection's arrow: nothing more is pressed. (Pins: so
    /// before.)
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn at_launch_an_answer_for_a_view_no_longer_shown_is_request_changed() {
        let w = world().await;
        w.codex().await;
        let (launch, list) = w.asks(json!({"text": hooks::list(0, 5)}), "Hooks").await;
        w.screen(&hooks::view(0), None);
        let e = w.answer(1, &launch, &list.id, "t").await.unwrap_err();
        let d = e.details.unwrap();
        assert_eq!((d["reason"].as_str(), d["current_request_id"].as_str()), (Some("request_changed"), Some(codex_ask(&launch, &hooks::view(0)).as_str())));
        assert!(w.keys().is_empty(), "{:?}", w.keys());

        let (launch, view) = w.asks(json!({"text": hooks::view(0), "on_key": [{"key": "down", "text": hooks::list(0, 5)}]}), "SessionStart hooks").await;
        let e = w.answer(2, &launch, &view.id, "o2").await.unwrap_err();
        let d = e.details.unwrap();
        assert_eq!((d["reason"].as_str(), d["current_request_id"].as_str()), (Some("request_changed"), Some(codex_ask(&launch, &hooks::list(0, 5)).as_str())));
        assert_eq!(w.keys(), ["down"]);
    }

    // The schedule, with the service running as the source runs it. The
    // binder's round waits on slow process lookups of the other terminals
    // (0.7 s each, about 4 s a round).

    const SLOW: Duration = Duration::from_millis(700);
    /// What the reads' period and the probe may add under a loaded test
    /// run (a binder round alone is about 4 s).
    const SLACK: Duration = Duration::from_millis(1500);

    /// The launch's reads do not wait for the binder's round: the agent's
    /// input box makes the launch `ready` once it has held for the hold.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_launch_is_ready_after_its_hold_while_the_binder_is_slow() {
        let w = world_with(track::READY_HOLD).await;
        w.slow_others(SLOW);
        w.screen(PROMPT, None);
        w.launch(1, "claude", false).await.expect("typed");
        w.screen(&claude_idle(), None);
        let shown = Instant::now();
        tokio::spawn(w.svc.clone().run());
        let took = w.within("ready", shown, Duration::from_secs(20), |t| t.launch.as_ref().is_some_and(|l| l.state == LaunchState::Ready)).await;
        assert!(took < track::READY_HOLD + SLACK, "ready {took:?} after the input box showed");
    }

    /// The hand-over does not wait for the binder's round: the launching
    /// terminal is probed when the launch becomes `ready`. The agent's
    /// session can be proved only after its input box first showed; the
    /// binder's period is 5 s.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_ready_launch_is_bound_at_once_not_at_the_binders_next_round() {
        let w = world_cfg(track::READY_HOLD, Duration::from_secs(5)).await;
        w.slow_others(SLOW);
        w.screen(PROMPT, None);
        w.launch(1, "claude", false).await.expect("typed");
        w.screen(&claude_idle(), None);
        let shown = Instant::now();
        tokio::spawn(w.svc.clone().run());
        // The box has been read (and the terminal probed: nothing to bind).
        tokio::time::sleep(Duration::from_millis(600)).await;
        let mut agent = w.agent_runs();
        let took = w.within("bound", shown, Duration::from_secs(20), bound).await;
        agent.kill().unwrap();
        agent.wait().unwrap();
        assert!(took < track::READY_HOLD + SLACK, "bound {took:?} after the input box showed");
    }

    /// An agent whose session can be proved as soon as its screen is up
    /// is bound at the first read that shows it, before its input box has
    /// held for `ready` (a hold of 3 s here; the binder's round was under
    /// way already, its period is 5 s).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_agent_is_bound_at_the_first_read_that_shows_it() {
        let hold = Duration::from_secs(3);
        let w = world_cfg(hold, Duration::from_secs(5)).await;
        w.slow_others(SLOW);
        w.screen(PROMPT, None);
        w.launch(1, "claude", false).await.expect("typed");
        tokio::spawn(w.svc.clone().run());
        tokio::time::sleep(Duration::from_millis(100)).await;
        let mut agent = w.agent_runs();
        w.within("named", Instant::now(), Duration::from_secs(5), |t| t.agent.is_some()).await;
        w.screen(&claude_idle(), None);
        let shown = Instant::now();
        let took = w.within("bound", shown, Duration::from_secs(20), bound).await;
        agent.kill().unwrap();
        agent.wait().unwrap();
        assert!(took < hold, "bound {took:?} after the agent's screen showed");
    }
}
