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
//! The shell back in the foreground ends a launch (`agent_exited`; after a
//! decline, removed) only after the agent was there: its own process
//! ([`Front::Agent`]: its adapter's process test, the one its binding
//! uses), or its own screen ([`Track::own_screen`]: its input box held, the
//! launch became `ready`; its startup ask, `asking`; its sign-in or
//! first-run setup, `needs_terminal`). What the shell runs on its own while
//! it starts or draws its prompt (a startup file's command, a forked shell,
//! command substitutions in the shell's own group) never counts. An agent
//! whose process the test does not know (an alias's or a wrapper's; Claude
//! Code before its first-run setup is done and its folder trusted, which
//! has no record yet) ends by the shell back once it showed one of those
//! screens, whatever its last frame still shows on the screen (Claude Code
//! leaves its trust dialog above the prompt after "No, exit", and its
//! first-run screen when it is ended there), else by the screen (the prompt
//! back after the command line) or by `launch_timeout`.
//! `launch.send` never types while the shell alone is in the foreground.
//!
//! # An agent started by hand
//!
//! A launch is an agent process in a terminal without a bound session,
//! whoever typed the command. A terminal whose binding names the agent's
//! process but no session (`awaiting_first_prompt`), of an agent Yahui can
//! start, on a runtime that takes `launch.send`, with no launch or a final
//! one, gets one of the source's own ([`AgentService::adopt`]): no line
//! typed, read and probed as any other, its first message sent and bound
//! the same ways (its records looked up since the agent process's start).
//! It is published only once it offers the agent's input box (`ready`) or
//! an ask (`asking`) ([`Track::published`]); it never needs the terminal,
//! times out or shows an unknown screen. It goes when the session is bound,
//! when the agent's process ends or the shell is back (never
//! `agent_exited`), and, until a message went in through it, after reads
//! that offer nothing ([`track::LOST_HOLD`]); the next tick may find the
//! agent again. It never refuses an `agent.launch` as `launch_active`.
//!
//! # The watcher (the bound)
//!
//! The watcher is a task of its own: the binder's rounds (process lookups
//! of up to 4 s each) and the conversation poller never hold back a
//! launch's reads. Only terminals with a launch that is not final are
//! read: every [`LAUNCH_EVERY`] while a published launch is `starting`,
//! every [`LAUNCH_SLOW`] otherwise (`asking`, `ready`, a `needs_terminal`
//! that is not final, an adopted launch not published), never while Yahui
//! types into the terminal. Each read is one screen read ([`READ_TIMEOUT`])
//! and, at the same time, one process lookup; the terminals due are read
//! at the same time.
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
//! An agent whose process never holds its record (Codex on its background
//! server) is not bound by any probe. For it the launch owns the first
//! message. Once the launch typed it (`launch.send`), each read of the
//! terminal ([`LAUNCH_EVERY`] while it waits) looks it up in the agent's
//! records ([`AgentService::find_first_prompt`], the adapter's
//! `started_with`: records begun since the launch line was typed, in the
//! agent process's directory, with that message first): exactly one, and
//! the same process still in front, binds the terminal to it while the turn
//! runs (from [`PROMPT_SETTLE`] after the message; proof `launch_prompt`,
//! an inference). More than one, or
//! none once the turn is over (or [`PROMPT_LOOKUP`] after the message), and
//! the launch falls back to its session check: once that message has had
//! its turn (the terminal's status working since, then idle or done; or
//! done) and a read shows the agent's empty input box while the terminal
//! is still not bound, the source runs the check once by itself
//! ([`AgentService::launch_check`], the walk of `agent.verify_session`). It
//! binds the session the agent's panel names; a refused or failed check
//! leaves the remedy to the user and is not run again for that launch.
//! An agent without such a lookup goes to the check directly.
//!
//! A first message typed in the terminal instead is found the same way once
//! its turn is over. While the launch has typed no message and the terminal
//! is not bound, each turn of the agent (the terminal's status working, then
//! idle or done; or done anew) is followed by one lookup with any first
//! message: exactly one session begun since the launch line was typed (an
//! agent started by hand: since its process started), in the agent
//! process's directory, with a user message, that no other terminal is bound
//! to and, where the agent's process is a client of a connected background
//! server, that the server has loaded, binds the terminal (`launch_prompt`).
//! None, or more than one: nothing is bound and nothing is typed (no session
//! check); the next turn looks again.
//!
//! An agent started by hand before this source started (its process's
//! start, as the binding's process proof has it, in an earlier second than
//! the source's start) may have had turns the source never saw, so an
//! unbound terminal says nothing about its conversation. Once its adopted
//! launch is `ready`, the terminal idle or done, a read shows the empty
//! input box and no lookup runs, the source runs the adapter's session
//! check by itself, once per agent process in a run, whatever happens to
//! the launch (removed after offering nothing and adopted again included),
//! and independently of the first-message fallback. It binds the session
//! the panel names, never a guess from the directory. An agent the source
//! saw start gets no such check: it had no turn the source missed. The
//! check waits until the adopted launch has existed for
//! [`ADOPTION_CHECK_HOLD`], so that another path (the agent's server, a
//! probe) binds the terminal first where it can; one bound by then is never
//! typed into, and the once-per-process mark is set only when the check
//! runs. A restart of the source starts over: an agent still unbound is
//! checked once again.
//!
//! # The probe
//!
//! The installed agents (`Runtime.launchers`): [`crate::launch::probe`] at
//! start, every [`probe::PROBE_EVERY`], and right after a launch found no
//! such command.

use super::screen::{not_sent, Answering, CONFIRM_WAIT, READ_TIMEOUT};
use super::*;
use crate::launch::adapter::{self, After, Def, LaunchScreen, Shell};
use crate::launch::probe;
use crate::launch::track::{self, Step, Track};
use std::time::SystemTime;
use yahui_agents::binding::{ProcessFacts, SessionRef};
use yahui_agents::screen::{self as scr, InputBox, Screen};
use yahui_protocol::catalog::{KnownState, Lifecycle};
use yahui_protocol::command::{AgentLaunch, LaunchAnswer, LaunchSend, ManagementCommand, ManagementResult};

/// How often a `starting` launch's terminal is read.
pub(super) const LAUNCH_EVERY: Duration = Duration::from_millis(300);
/// How often any other launch's terminal is read.
const LAUNCH_SLOW: Duration = Duration::from_secs(1);
/// How long one lookup of a terminal's process facts may take.
const FACTS_TIMEOUT: Duration = Duration::from_secs(4);
/// The read of the shell before the line is typed.
const BEFORE_READ: Duration = Duration::from_secs(1);
/// How often a terminal the catalog has a program in front of is read
/// again while a launch waits for its shell.
const IDLE_RETRY: Duration = Duration::from_millis(200);
/// How often the screen is read while an answer waits for it.
const ANSWER_POLL: Duration = Duration::from_millis(250);
/// How long after the launch's first message its record is looked for
/// while the turn runs (the record shows within about a second of the
/// message: the agent writes it when the turn starts).
const PROMPT_LOOKUP: Duration = Duration::from_secs(30);
/// How long after the launch's first message one session found is bound:
/// another client's identical first message, sent up to about this long
/// after this one, has its record by then too and makes a second session
/// (observed: a record within 0.4 s of its message). Before it, one found
/// may be another's whose record came first.
const PROMPT_SETTLE: Duration = Duration::from_secs(2);
/// How long an adopted launch of an agent started before the source exists
/// before its session check may run: another path (the agent's server
/// binds such a terminal within about 2 s of the source seeing it) binds
/// it first where it can, and nothing is typed into it.
pub(super) const ADOPTION_CHECK_HOLD: Duration = Duration::from_secs(5);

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
    /// The line was typed (or may have been), or the agent was started by
    /// hand: the watcher reads.
    typed: bool,
    /// The agent's own process was in the terminal's foreground
    /// ([`Front::Agent`]). With [`Track::own_screen`] (its box held, its ask,
    /// its sign-in or first-run setup shown), the agent was there: the shell
    /// alone in front since ends the launch.
    agent_seen: bool,
    /// The agent was started by hand (no line typed by Yahui): its process.
    adopted: Option<ProcessKey>,
    /// An answer or a message is being typed: the watcher keeps off.
    busy: bool,
    next_read: Instant,
    /// A binding probe of the terminal runs ([`AgentService::probe_launch`]).
    probing: bool,
    /// When the next binding probe is due.
    next_probe: Instant,
    /// What of the agent's own the reads last showed ([`shown_of`]).
    shown: Option<&'static str>,
    /// The settings the agent's input box showed at the last read that
    /// found it ([`AgentDef::shown_settings`]): a `ready` launch's.
    settings: Vec<yahui_protocol::agent::Setting>,
    /// When the line was about to be typed (an agent started by hand: when
    /// its process started): records begun since may be the agent's.
    launched_at: SystemTime,
    /// The first message the launch typed (`launch.send`).
    prompt: Option<FirstPrompt>,
    /// A turn of the agent began: the terminal's status was `working` (or
    /// turned `done`) since the launch's first message, or since the last
    /// turn's end a lookup followed.
    worked: bool,
    /// The terminal's status at the last read.
    last_status: Option<KnownState>,
    /// A lookup in the agent's records runs.
    looking: bool,
    /// No lookup of the first message in the records (it found nothing to
    /// bind, or the message was checked by the keystroke match of the
    /// agent's server): the session check is next.
    fallback: bool,
    /// The session check of the launch ran (once).
    checked: bool,
    /// The agent was started by hand before this source started (its
    /// process's start in an earlier second than [`Inner::source_start`]):
    /// this source may have missed its turns, so its session check runs at
    /// adoption, at most once per process in a run
    /// ([`Inner::adoption_checks`]), independently of [`Launch::checked`]:
    /// not before this time ([`ADOPTION_CHECK_HOLD`] after the adoption).
    missed: Option<Instant>,
}

/// The first message a launch typed, as its record is looked up by
/// ([`AgentService::find_first_prompt`]).
struct FirstPrompt {
    /// The text as typed.
    text: String,
    sent: Instant,
    /// The agent's process then (the terminal's binding, not bound yet).
    process: Option<ProcessKey>,
}

/// One lookup of a launch's first message in the agent's records.
struct Lookup {
    def: &'static AgentDef,
    since: SystemTime,
    /// The message the launch typed; `None`: a turn Yahui did not send
    /// ended, any first message.
    text: Option<String>,
    /// When the launch typed it.
    sent: Option<Instant>,
    process: ProcessKey,
    /// The turn was over when it started: nothing found means fallback.
    turn_over: bool,
}

/// What an answer or a message needs of its launch (the launch held busy).
struct Held {
    def: Def,
    session: String,
    native: String,
    command: String,
    before: Option<Arc<Screen>>,
}

/// A launch's ask answered (`launch.answer`, the launch held), or the
/// overlay over its box taken away before a message sent anyway
/// (`launch.send`): keys as the launch types them
/// ([`Backend::launch_input`]), the screen as its launch reader reads it
/// (an ask is its dialog, the agent's box its input box; anything else is
/// neither), nothing recorded.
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
            LaunchScreen::Ready { input: Some(input), .. } => ScreenState::Input { input },
            _ => ScreenState::Unknown { why: "no_ask" },
        })
    }

    fn request_id(&self, d: &scr::Dialog) -> RequestId {
        track::ask_id(self.launch.as_str(), d)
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

/// What of the agent's own a read shows: its input box, an ask. `None`:
/// the shell, a start screen, an unknown screen.
fn shown_of(s: &LaunchScreen) -> Option<&'static str> {
    match s {
        LaunchScreen::Ready { .. } => Some("input"),
        LaunchScreen::Ask(_) => Some("ask"),
        _ => None,
    }
}

fn hash_of(text: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    h.finish()
}

/// What the terminal's foreground holds, by the backend's process facts
/// (Herdr: the processes of the foreground group and the shell's pid).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Front {
    /// The shell alone (its own pid, or processes named as a shell).
    Shell,
    /// The agent's own process ([`Def::owns`]), whatever runs beside it.
    Agent,
    /// Another program: what the shell runs while it starts or draws its
    /// prompt, an alias's or wrapper's process, anything else.
    Other,
}

/// What `f` says is in the foreground; `own`: the agent's process test.
/// `None`: the facts list no foreground.
fn front_of(f: &ProcessFacts, own: impl Fn(u32) -> bool) -> Option<Front> {
    if f.candidates.is_empty() {
        return None;
    }
    if f.candidates.iter().any(|p| own(*p)) {
        return Some(Front::Agent);
    }
    let shell = |pid: u32| f.root_pid == Some(pid) || f.procs.iter().any(|p| p.pid == pid && p.name.as_deref().is_some_and(adapter::is_shell));
    Some(if f.candidates.iter().all(|p| shell(*p)) { Front::Shell } else { Front::Other })
}

/// Whether process `p` (pid and start) still runs.
fn alive(p: &ProcessKey) -> bool {
    yahui_agents::binding::inspect(p.pid).is_some_and(|x| x.start == p.start)
}

/// When process `p` started (whole seconds, rounded down); `None` when it
/// no longer runs.
fn started_at(p: &ProcessKey) -> Option<SystemTime> {
    let x = yahui_agents::binding::inspect(p.pid).filter(|x| x.start == p.start)?;
    let secs = u64::try_from(yahui_agents::binding::start_unix(&x)?).ok()?;
    Some(SystemTime::UNIX_EPOCH + Duration::from_secs(secs))
}

/// What one read of a launch's terminal needs ([`AgentService::look`]).
struct Due {
    terminal: TerminalId,
    id: LaunchId,
    session: String,
    native: String,
    def: Def,
    adopted: Option<ProcessKey>,
    /// The terminal's status as the catalog has it.
    status: Option<KnownState>,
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
                // Before the foreground: the agent being started is that
                // program. An agent started by hand is the foreground's.
                if inner.launches.get(terminal).is_some_and(|l| !l.track.state.is_final() && l.adopted.is_none()) {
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
                            agent_seen: false,
                            adopted: None,
                            busy: false,
                            next_read: now,
                            probing: false,
                            next_probe: now,
                            shown: None,
                            settings: Vec::new(),
                            launched_at: SystemTime::now(),
                            prompt: None,
                            worked: false,
                            last_status: None,
                            looking: false,
                            fallback: false,
                            checked: false,
                            missed: None,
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
        self.adopt();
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
                    let status = x.status.as_ref().map(|s| s.known_state());
                    due.push(Due { terminal: t, id: l.id.clone(), session: l.session.clone(), native: l.native.clone(), def: l.def, adopted: l.adopted.clone(), status });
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
        for d in due {
            let this = self.clone();
            reads.spawn(async move { this.look(d).await });
        }
        while reads.join_next().await.is_some() {}
    }

    /// Agents started by hand that wait for their first message (see the
    /// module docs): each gets a launch of the source's own, read from the
    /// next tick on and published once it offers something. A final launch
    /// it replaces is taken out of the catalog at once.
    fn adopt(&self) {
        let mut replaced = false;
        let found: Vec<(TerminalId, Def, ProcessKey)> = {
            let inner = self.inner.lock().unwrap();
            inner
                .bindings
                .iter()
                .filter(|(t, b)| b.token.is_none() && b.reason == "awaiting_first_prompt" && inner.launches.get(*t).is_none_or(|l| l.track.state.is_final()))
                .filter_map(|(t, b)| Some((t.clone(), adapter::definition(b.agent.kind)?, b.process.clone()?)))
                .collect()
        };
        for (t, def, process) in found {
            // The engine first (its lock is never taken under ours).
            let Some((rv, native)) = self.engine.locate(IdKind::Terminal, t.as_str()) else { continue };
            if !rv.capabilities.iter().any(|c| c == "launch.send") {
                continue;
            }
            // A process that ended is not adopted.
            let Some(since) = started_at(&process) else { continue };
            let key = format!("{t}\u{1f}{}\u{1f}{}", process.pid, process.start);
            let id = LaunchId::from(format!("ln_{}", yahui_agents::follower::short_hash(key.as_bytes()).trim_start_matches('g')));
            let now = Instant::now();
            let mut inner = self.inner.lock().unwrap();
            let still = inner.bindings.get(&t).is_some_and(|b| b.token.is_none() && b.process.as_ref() == Some(&process))
                && inner.launches.get(&t).is_none_or(|l| l.track.state.is_final());
            if !still {
                continue;
            }
            // `since` is in whole seconds, rounded down: a start in the
            // source's own second counts as after it.
            let missed = (since + Duration::from_secs(1) <= inner.source_start).then(|| now + inner.adoption_check_hold);
            info!(terminal = %t, agent = def.kind(), launch = %id, "an agent started by hand waits for its first message; its launch is read");
            replaced |= inner.launches.insert(
                t,
                Launch {
                    id,
                    def,
                    command: String::new(),
                    session: rv.session.clone(),
                    native,
                    track: Track::adopted(now, self.cfg.launch_ready_hold),
                    token_at_launch: None,
                    before: None,
                    typed: true,
                    agent_seen: false,
                    adopted: Some(process),
                    busy: false,
                    next_read: now,
                    probing: false,
                    next_probe: now + self.cfg.bind_interval,
                    shown: None,
                    settings: Vec::new(),
                    launched_at: since,
                    prompt: None,
                    worked: false,
                    last_status: None,
                    looking: false,
                    fallback: false,
                    checked: false,
                    missed,
                },
            )
            .is_some();
        }
        if replaced {
            self.engine.republish();
        }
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

    /// What terminal `native`'s foreground holds now, by one lookup of its
    /// process facts ([`FACTS_TIMEOUT`] at most); `None`: no facts, or no
    /// foreground in them.
    async fn front_now(&self, session: &str, native: &str, def: Def) -> Option<Front> {
        let backend: Arc<dyn Backend> = self.engine.backend().clone();
        let facts = tokio::time::timeout(FACTS_TIMEOUT, backend.terminal_process(session, native)).await.ok().flatten()?;
        let env = self.cfg.env.clone();
        // The process test may read a record (Claude Code's).
        tokio::task::spawn_blocking(move || front_of(&facts, |pid| def.owns(&facts, pid, env.as_ref()))).await.ok().flatten()
    }

    /// One read of a launching terminal and what follows from it.
    async fn look(self: &Arc<Self>, d: Due) {
        let (t, id, status) = (&d.terminal, &d.id, d.status);
        let backend: Arc<dyn Backend> = self.engine.backend().clone();
        let read = tokio::time::timeout(READ_TIMEOUT, backend.terminal_screen(&d.session, &d.native));
        let front = async {
            let front = self.front_now(&d.session, &d.native, d.def).await;
            let ended = match d.adopted.clone() {
                Some(p) => tokio::task::spawn_blocking(move || !alive(&p)).await.unwrap_or(false),
                None => false,
            };
            (front, ended)
        };
        // What tells the box's status line parts apart (the agent's cached
        // choices; read off the async thread).
        let known = async {
            let (svc, def) = (self.clone(), d.def.agent);
            match def.status_line {
                Some(_) => tokio::task::spawn_blocking(move || svc.known_for(def, None)).await.unwrap_or_default(),
                None => Default::default(),
            }
        };
        let (read, (front, ended), known) = tokio::join!(read, front, known);
        let now = Instant::now();
        let (step, probe_now, check, lookup, settings_moved) = {
            let mut inner = self.inner.lock().unwrap();
            let unbound = inner.bindings.get(t).filter(|b| b.token.is_none()).and_then(|b| b.process.clone());
            let unchecked = d.adopted.as_ref().is_some_and(|p| !inner.adoption_checks.contains(p));
            let Some(l) = inner.launches.get_mut(t).filter(|l| l.id == *id && !l.busy && !l.track.state.is_final()) else {
                return;
            };
            // A turn began: working, or done anew (a turn shorter than a read).
            if status == Some(KnownState::Working) || (status == Some(KnownState::Done) && l.last_status.is_some_and(|s| s != KnownState::Done)) {
                l.worked = true;
            }
            l.last_status = status;
            let mut empty_box = false;
            if front == Some(Front::Agent) {
                l.agent_seen = true;
            }
            let mut probe_now = false;
            let mut settings_moved = false;
            let step = match &read {
                // The process of an agent started by hand ended.
                _ if ended => Step::Remove,
                Ok(Ok(text)) => {
                    let screen = screen_of(text);
                    // The agent was there (its own process, or its own
                    // screen) and the shell is alone in front: it ended,
                    // whatever its last frame still shows.
                    let was_there = l.agent_seen || l.track.own_screen();
                    let shell = Shell { command: &l.command, before: l.before.as_deref(), returned: was_there && front == Some(Front::Shell) };
                    let seen = l.def.read(&screen, &shell);
                    empty_box = matches!(seen, LaunchScreen::Ready { input: Some(InputBox::Empty), .. });
                    // The settings its box shows (a menu over it hides the
                    // line: the last read stands).
                    if matches!(seen, LaunchScreen::Ready { input: Some(_), .. }) {
                        let settings = l.def.agent.shown_settings(&screen, &known);
                        settings_moved = settings != l.settings && l.track.state == LaunchState::Ready;
                        l.settings = settings;
                    }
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
            if step == Step::Remove {
                inner.launches.remove(t);
                drop(inner);
                info!(terminal = %t, launch = %id, by_hand = d.adopted.is_some(), "the launch is removed: the agent ended after a decline, or one started by hand ended or offers nothing");
                self.engine.republish();
                return;
            }
            if step == Step::Set(LaunchState::Ready) {
                probe_now = true;
            }
            if probe_now {
                l.next_probe = now;
            }
            let started_with = l.def.agent.started_with.is_some();
            // The launch's first message waits for its record.
            let waiting = started_with && l.prompt.is_some() && !l.fallback && !l.checked && unbound.is_some();
            let fast = (l.track.state == LaunchState::Starting && l.track.published()) || waiting;
            l.next_read = now + if fast { LAUNCH_EVERY } else { LAUNCH_SLOW };
            let turn_over = status == Some(KnownState::Done) || (l.worked && status == Some(KnownState::Idle));
            // Looked up in the agent's records, one lookup at a time: the
            // launch's first message until it bound or fell back; without a
            // message from the launch, any first message after each turn.
            let lookup = match (&l.prompt, &unbound) {
                (Some(p), Some(process)) if waiting && !l.looking => {
                    Some(Lookup { def: l.def.agent, since: l.launched_at, text: Some(p.text.clone()), sent: Some(p.sent), process: p.process.clone().unwrap_or_else(|| process.clone()), turn_over })
                }
                (None, Some(process)) if started_with && l.worked && matches!(status, Some(KnownState::Idle | KnownState::Done)) && !l.looking => {
                    l.worked = false;
                    Some(Lookup { def: l.def.agent, since: l.launched_at, text: None, sent: None, process: process.clone(), turn_over: true })
                }
                _ => None,
            };
            l.looking |= lookup.is_some();
            // The launch's first message has had its turn, nothing bound the
            // terminal and the lookup gave nothing to bind: the session
            // check, once.
            let check = l.track.state == LaunchState::Ready
                && l.prompt.is_some()
                && !l.checked
                && turn_over
                && empty_box
                && unbound.is_some()
                && !l.looking
                && (!started_with || l.fallback);
            if check {
                l.checked = true;
            }
            // An agent started by hand before this source may already have
            // a conversation whose turns the source did not see: its own
            // panel is asked once, not a guess from a shared directory. One
            // the source saw start has nothing to recover. It waits out the
            // adoption hold: a terminal another path binds meanwhile is
            // never typed into.
            let recover = l.missed.is_some_and(|at| now >= at)
                && unchecked
                && l.prompt.is_none()
                && l.def.agent.session_check.is_some()
                && matches!(status, Some(KnownState::Idle | KnownState::Done))
                && l.track.state == LaunchState::Ready
                && empty_box
                && unbound.is_some()
                && !l.looking;
            if let Some(p) = d.adopted.clone().filter(|_| recover) {
                inner.adoption_checks.insert(p);
            }
            (step, probe_now, check || recover, lookup, settings_moved)
        };
        if probe_now {
            self.probe_launch(t, id);
        }
        if let Some(lookup) = lookup {
            tokio::spawn(self.clone().find_first_prompt(t.clone(), id.clone(), lookup));
        }
        if check {
            tokio::spawn(self.clone().launch_check(t.clone(), id.clone()));
        }
        if let Step::Set(s) = step {
            info!(terminal = %t, launch = %id, state = s.word(), reason = ?match &s { LaunchState::NeedsTerminal { reason, .. } => Some(reason.word()), _ => None }, "launch state");
            if matches!(s, LaunchState::NeedsTerminal { reason: LaunchReason::CommandNotFound, .. }) {
                // What is installed may have changed.
                self.launch_probe.notify_one();
            }
            self.engine.republish();
        } else if settings_moved {
            self.engine.republish();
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
                    self.wait_held(h, |s| matches!(s, LaunchScreen::Ready { input: Some(InputBox::Empty | InputBox::Unreadable), .. })).await
                }
            };
            r.confirmed = Some(there && t.input(self, AgentInput::Key { key: then.key }).await.is_ok());
        }
        Ok((r, declined))
    }

    /// `launch.send`: as `prompt.submit` for text alone: the text checked,
    /// the gate, the foreground checked not to be the shell alone, the
    /// screen checked to show the agent's input box free,
    /// then the text and the submit key once. Sent anyway (`force`, 03.03
    /// §9 "Send anyway"): also to a launch that needs the terminal for a
    /// screen Yahui does not recognise, and without the screen check, except
    /// that over an overlay whose dismiss key the reader names that key is
    /// pressed first and the empty input box awaited
    /// ([`AgentService::dismiss_overlay`]); a refusal on Yahui's own reading
    /// says it may be sent anyway.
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
        let mut keyed = false;
        let r: Result<(), ApiError> = async {
            // The shell alone in the foreground: the agent ended, whatever
            // its old screen still shows (never typed into, also with force).
            // No facts: no verdict, the screen decides.
            if self.front_now(&h.session, &h.native, h.def).await == Some(Front::Shell) {
                return Err(unavailable(UnavailableReason::NotReady, "the agent is not at its input box"));
            }
            let read = self.read_held_screen(&h).await;
            let dismiss = match &read {
                Ok((LaunchScreen::Ready { input: None, dismiss }, _)) => *dismiss,
                _ => None,
            };
            let checked: Result<(), ApiError> = match read {
                Ok((LaunchScreen::Ready { input: Some(InputBox::Empty | InputBox::Unreadable), .. }, _)) => Ok(()),
                Ok((LaunchScreen::Ready { input: Some(InputBox::Draft), .. }, _)) => Err(message_refusal(refusal(
                    ApiErrorCode::DraftConflict,
                    &UnavailableReason::DraftPresent.word(),
                    "the agent's input box holds a draft; sending would merge with it",
                ))),
                Ok((LaunchScreen::Ready { input: None, .. }, _)) => Err(message_refusal(unavailable(UnavailableReason::MenuOpen, "a menu is open over the agent's input box"))),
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
                    // An overlay the reader names a dismiss key for (omp's
                    // launch notice: Esc) would take the paste: its key
                    // first, then the empty input box awaited, as for a
                    // bound session.
                    if let Some(key) = dismiss {
                        self.dismiss_overlay(&Launching { h: &h, terminal, launch: &c.launch_id }, key).await?;
                    }
                }
                Err(e) => return Err(e),
            }
            let backend: Arc<dyn Backend> = self.engine.backend().clone();
            // With a server path the message names its thread
            // (`keystroke`, `agent_server_bind.rs`).
            let watch = self.key_watch(terminal, &text);
            keyed = watch.is_some();
            let r = backend.launch_input(&h.session, &h.native, AgentInput::Prompt { text: text.clone(), submit_key: input_def.submit_key }).await;
            self.keyed(watch);
            r
        }
        .await;
        let typed = r.is_ok();
        let process = self.inner.lock().unwrap().bindings.get(terminal).filter(|b| b.token.is_none()).and_then(|b| b.process.clone());
        self.release_launch(terminal, &c.launch_id, |l| {
            l.track.sent |= typed;
            if typed && l.prompt.is_none() {
                l.prompt = Some(FirstPrompt { text, sent: Instant::now(), process });
                // Its turn is counted from here.
                l.worked = false;
                // Bound by the keystroke match, not by a lookup in the
                // records; the session check stays the last way.
                l.fallback |= keyed;
            }
        });
        if typed {
            info!(terminal = %terminal, launch = %c.launch_id, "message typed into a starting agent");
        }
        r
    }

    /// One lookup of a launch's first message in the agent's records
    /// ([`AgentDef::started_with`], see the module docs), in the agent
    /// process's working directory: the message the launch typed, or any
    /// first message after a turn Yahui did not send. A session another
    /// terminal is bound to is no candidate, nor, where the agent's process
    /// is a client of a connected background server, one the server has not
    /// loaded. Exactly one, and a fresh proof that the same process is in
    /// front holding none: the terminal bound to it ([`verify::LAUNCH_PROMPT`]);
    /// the launch ends in that catalog change; the launch's own message found
    /// before [`PROMPT_SETTLE`] is looked up again. For the launch's own
    /// message, more than one, a binding that did not take, no directory, or
    /// none once the turn was over or [`PROMPT_LOOKUP`] after the message:
    /// the launch falls back to its session check. After a turn Yahui did not
    /// send nothing else happens.
    async fn find_first_prompt(self: Arc<Self>, t: TerminalId, id: LaunchId, q: Lookup) {
        let (Some(started), Some(env)) = (q.def.started_with, self.cfg.env.clone()) else { return };
        let (pid, since, text) = (q.process.pid, q.since, q.text.clone());
        let found = tokio::task::spawn_blocking(move || yahui_agents::binding::cwd_of(pid).map(|dir| started(&env, since, &dir, text.as_deref()))).await.ok().flatten();
        let found = match found {
            Some(f) => Some(self.unclaimed(&t, &q, f).await),
            None => None,
        };
        let settled = q.sent.is_none_or(|s| s.elapsed() >= PROMPT_SETTLE);
        let bound = match found.as_deref() {
            Some([one]) if settled => self.bind_first_prompt(&t, &q, one).await,
            _ => false,
        };
        let fallback = q.sent.is_some_and(|sent| match found.as_deref() {
            Some([]) => q.turn_over || sent.elapsed() > PROMPT_LOOKUP,
            Some([_]) => settled && !bound,
            Some(_) | None => true,
        });
        if let Some(l) = self.inner.lock().unwrap().launches.get_mut(&t).filter(|l| l.id == id) {
            l.looking = false;
            l.fallback |= fallback;
        }
        let by = if q.text.is_some() { "the launch's first message" } else { "a turn Yahui did not send" };
        let sessions = found.as_ref().map(Vec::len);
        if bound {
            info!(terminal = %t, launch = %id, by, after_message_ms = q.sent.map(|s| s.elapsed().as_millis() as u64), "bound to the one session begun since the launch");
        } else if fallback {
            info!(terminal = %t, launch = %id, sessions, "the launch's first message bound nothing; its session check is next");
        } else if q.text.is_none() && sessions != Some(0) {
            info!(terminal = %t, launch = %id, by, sessions, "not one session begun since the launch; the terminal stays unbound");
        }
    }

    /// The sessions `found` that may be the launch's: none another terminal
    /// is bound to; where the agent's process is a client of a connected
    /// background server, only main threads the server has loaded.
    async fn unclaimed(&self, t: &TerminalId, q: &Lookup, found: Vec<SessionRef>) -> Vec<SessionRef> {
        let others: std::collections::BTreeSet<String> = {
            let inner = self.inner.lock().unwrap();
            inner.convs.values().filter(|c| c.agent.kind == q.def.kind && c.terminal.as_ref().is_some_and(|o| o != t)).map(|c| c.session_id.clone()).collect()
        };
        let mut out: Vec<SessionRef> = found.into_iter().filter(|s| !others.contains(&s.session_id)).collect();
        if let Some(home) = self.attached_home(t, &q.process) {
            let mut loaded = Vec::new();
            for s in out {
                if self.attach.read_thread(&home, &s.session_id).await.is_some_and(|i| i.main() && i.status != yahui_agents::server::Status::NotLoaded) {
                    loaded.push(s);
                }
            }
            out = loaded;
        }
        out
    }

    /// The terminal bound to the session `s` its launch's first message
    /// began, when a fresh proof shows the launch's process in front,
    /// holding no session.
    async fn bind_first_prompt(&self, t: &TerminalId, q: &Lookup, s: &SessionRef) -> bool {
        let (Some((rt, native)), Some(term)) = (self.engine.locate(IdKind::Terminal, t.as_str()), self.engine.terminal(t.as_str())) else { return false };
        if !matches!(self.prove(&rt, &native, q.def, &term).await, Some(Resolution::NotStarted { process }) if process == q.process) {
            return false;
        }
        self.bind_checked(t, q.def, &q.process, &s.session_id, s.path.clone(), Default::default(), Some(verify::LAUNCH_PROMPT)).is_some()
    }

    /// The session check a launch runs once by itself (see the module
    /// docs): admitted and walked as `agent.verify_session` of an unbound
    /// terminal, under a command id of the launch's own. Its result is
    /// logged; whatever it is, the gate is released (a panel left open is
    /// read as a menu by the next input's screen check).
    async fn launch_check(self: Arc<Self>, t: TerminalId, id: LaunchId) {
        let command = CommandId::from(format!("{}_check", id.as_str()));
        let adm = match self.admit_check(&command, &t).await {
            Ok(a) => a,
            Err(e) => {
                info!(terminal = %t, launch = %id, error = %e.message, "the launch's session check was not run");
                return;
            }
        };
        let r = self.verify_session(&adm).await;
        self.finish(&t, &command, Delivered::Settled);
        match r {
            Ok(v) => info!(terminal = %t, launch = %id, outcome = ?v.outcome, reason = ?v.reason, "the launch's session check"),
            Err(e) => info!(terminal = %t, launch = %id, error = %e.message, "the launch's session check stopped"),
        }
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
        // An agent started by hand that has offered nothing yet.
        if !l.track.published() {
            return;
        }
        let settings = if l.track.state == LaunchState::Ready { l.settings.clone() } else { Vec::new() };
        t.launch = Some(TerminalLaunch { id: l.id.clone(), agent: l.def.kind().to_owned(), state: l.track.state.clone(), settings });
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
        world_os(hold, bind, None).await
    }

    /// [`world_cfg`] whose service reads `os` (else the real one) for the
    /// agents' background servers.
    async fn world_os(hold: Duration, bind: Duration, os: Option<crate::agent::attach::Os>) -> World {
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
        let cfg = AgentConfig {
            env: Some(Env::from_home(dir.path())),
            launch_ready_hold: hold,
            bind_interval: bind,
            unheld_file: Some(dir.path().join(UNHELD_FILE)),
            ..AgentConfig::default()
        };
        let svc = match os {
            Some(os) => AgentService::new_with(engine.clone(), cfg, os),
            None => AgentService::new(engine.clone(), cfg),
        };
        engine.set_launchers(["claude", "codex", "agy"].iter().map(|k| adapter::definition(k).unwrap().launcher()).collect());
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
                    screen_holds: false,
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

    /// Claude Code's folder trust as it is drawn under the command line
    /// (title, options and hint row as the agent words them, the rest in
    /// our own words).
    fn claude_trust_frame() -> String {
        let rule = "─".repeat(80);
        format!(
            "{rule}\n Accessing workspace:\n\n /Users/example/app\n\n A check before it starts: do you trust the files in this folder? Look\n \
             through them first if you are not sure.\n\n ❯ No, exit\n   Yes, I trust this folder\n\n Enter to confirm · Esc to cancel"
        )
    }

    /// Claude Code's folder trust in a shell whose prompt is one character
    /// (`$ `: not told apart from an agent's own rows), its process not
    /// recognised (Claude Code writes no record before the folder is
    /// trusted). Claude Code ends and leaves its last frame on the screen,
    /// its two lines and the prompt under it; the shell is alone in front.
    /// After "No, exit" through Yahui the launch is removed; answered in the
    /// terminal, it is `agent_exited`. Before: the frame left on the screen
    /// was read as the ask again and the launch stayed `asking`.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_shell_back_after_an_ask_ends_the_launch_whatever_its_last_frame_shows() {
        for declined in [true, false] {
            let w = world().await;
            w.screen("$", None);
            w.launch(1, "claude", false).await.expect("typed");
            w.ctl("fake.set_terminal", json!({"busy": null}));
            let typed = format!("$ {}\n\n{}", claude_command(false), claude_trust_frame());
            let ended = format!("{typed}\n\nClaude Code did not start: the folder is not trusted.\nStart it again and choose Yes, or start it in another folder.\n$");
            w.screen(&typed, Some(&ended));
            w.front(SHELL, &[(SHELL + 9, "claude")]);
            let l = w.watch("asking", |l| l.is_some_and(|l| l.state.word() == "asking")).await.unwrap();
            if declined {
                let LaunchState::Asking { ask } = &l.state else { unreachable!() };
                let no = ask.options.iter().find(|o| o.kind == OptionKind::Decline).unwrap().id.clone();
                let t = w.public().await;
                let c = ManagementCommand::LaunchAnswer(LaunchAnswer { terminal_id: TerminalId::from("term-1"), launch_id: l.id.clone(), request_id: ask.id.clone(), option_id: no });
                let r = w.svc.launch_command(&CommandId::from("a-1"), &w.rt(), &t, &c, Instant::now()).await;
                w.svc.finish(&t, &CommandId::from("a-1"), Delivered::Settled);
                assert!(r.is_ok(), "{r:?}");
                assert_eq!(w.keys(), ["enter"]);
                assert_eq!(w.fake_screen(), ended);
            } else {
                w.screen(&ended, None);
            }
            w.front(SHELL, &[(SHELL, "bash")]);
            if declined {
                w.watch("removed", |l| l.is_none()).await;
            } else {
                let l = w.watch("agent_exited", |l| l.is_some_and(|l| l.state.is_final())).await.unwrap();
                assert_eq!(l.state, LaunchState::NeedsTerminal { reason: LaunchReason::AgentExited, detail: None, overridable: false, diagnosis: None });
            }
        }
    }

    /// Claude Code's first-run text style choice as drawn under the command
    /// line (the adapter's `launch-theme` screen without its first row).
    fn claude_theme_frame() -> String {
        let t = include_str!("../../yahui-agents/tests/fixtures/screens/claude/launch-theme.txt");
        t.split_once('\n').unwrap().1.trim_end().to_owned()
    }

    /// Claude Code stopped at its first-run setup (its text style choice),
    /// its process not recognised (it has no record before that setup is
    /// done), then ended from outside: the shell alone in front, the choice
    /// still on the screen and the shell's prompt under it not told apart (a
    /// prompt of one character; or the agent had cleared the screen, so the
    /// command line is gone). The launch is `agent_exited`. Before: it stayed
    /// `needs_terminal` `first_run_setup` (only the box or an ask counted as
    /// the agent's own screen).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_shell_back_after_a_first_run_screen_ends_the_launch() {
        let frame = claude_theme_frame();
        // The prompt before the line is typed, and the screen while the agent runs.
        let shapes = [("$", format!("$ {}\n\n{frame}", claude_command(false))), (PROMPT, frame.clone())];
        for (prompt, running) in shapes {
            let w = world().await;
            w.screen(prompt, None);
            w.launch(1, "claude", false).await.expect("typed");
            w.ctl("fake.set_terminal", json!({"busy": null}));
            w.screen(&running, None);
            w.front(SHELL, &[(SHELL + 9, "claude")]);
            w.watch("first_run_setup", |l| l.is_some_and(|l| matches!(l.state, LaunchState::NeedsTerminal { reason: LaunchReason::FirstRunSetup, .. }))).await;
            w.screen(&format!("{running}\n{prompt}"), None);
            w.front(SHELL, &[(SHELL, "bash")]);
            let l = w.watch("agent_exited", |l| l.is_some_and(|l| l.state.is_final())).await.unwrap();
            assert_eq!(l.state, LaunchState::NeedsTerminal { reason: LaunchReason::AgentExited, detail: None, overridable: false, diagnosis: None }, "prompt {prompt}");
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_command_not_found_is_final_until_replaced() {
        let w = world().await;
        w.screen(PROMPT, None);
        w.launch(1, "codex", false).await.expect("typed");
        let cmd = "codex";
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

    // The terminal's foreground: the shell back ends a launch only after
    // the agent's own process was there.

    /// Pids no process has (above the highest pid Linux and macOS give).
    const SHELL: u32 = 4_200_000;

    impl World {
        /// The terminal's foreground as the backend lists it: `procs` (pid,
        /// name, the name also its argv0) of the terminal whose shell is
        /// `shell`.
        fn front(&self, shell: u32, procs: &[(u32, &str)]) {
            let fg: Vec<serde_json::Value> = procs.iter().map(|(pid, name)| json!({"pid": pid, "name": name, "argv0": name})).collect();
            self.ctl("fake.set_terminal", json!({"pid": shell, "foreground": fg}));
        }
    }

    fn agy_command() -> String {
        adapter::definition("agy").unwrap().line(false).command
    }

    /// agy 1.5.32's first screen: its empty input box.
    fn agy_start() -> String {
        include_str!("../../yahui-agents/tests/fixtures/screens/agy/v1532-start.txt").to_owned()
    }

    /// A slow shell start (startup files that run programs, observed with
    /// zsh): the line typed ahead is echoed, the shell runs its own
    /// programs in the foreground and is alone in front again before it
    /// runs agy. The launch stays `starting`, then is `ready` on agy's
    /// box. Before: the first program in front counted as the agent and
    /// the shell alone after it as the agent gone (`agent_exited`, final).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_slow_shell_start_is_not_the_agent_exiting() {
        let w = world().await;
        w.screen("", None);
        w.launch(1, "agy", false).await.expect("typed");
        // No busy flag from the backend: its process facts say what is in front.
        w.ctl("fake.set_terminal", json!({"busy": null}));
        let cmd = agy_command();
        let s = SHELL;
        let steps: [&[(u32, &str)]; 5] = [
            &[(s, "zsh")],
            &[(s + 1, "getent")],
            &[(s + 2, "zsh")],
            &[(s + 2, "zsh"), (s + 3, "zsh"), (s + 4, "zsh"), (s + 5, "tail"), (s + 6, "printf"), (s + 7, "cut"), (s + 8, "sed")],
            &[(s, "zsh")],
        ];
        for (i, fg) in steps.iter().enumerate() {
            if i == 4 {
                w.screen(&format!("{cmd}\n{PROMPT} {cmd}"), None);
            }
            w.front(s, fg);
            w.tick().await;
            assert_eq!(w.term().await.launch.map(|l| l.state), Some(LaunchState::Starting), "step {i}: {fg:?}");
        }
        w.front(s, &[(s + 9, "agy")]);
        w.screen(&format!("{cmd}\n{PROMPT} {cmd}\n{}", agy_start()), None);
        w.watch("ready", |l| l.is_some_and(|l| l.state == LaunchState::Ready)).await;
    }

    /// agy's own process in front, then the shell alone: the agent ended,
    /// `agent_exited` (final, nothing to send anyway).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_shell_back_after_the_agent_ends_the_launch() {
        let w = world().await;
        w.screen("", None);
        w.launch(1, "agy", false).await.expect("typed");
        w.ctl("fake.set_terminal", json!({"busy": null}));
        let cmd = agy_command();
        w.screen(&format!("{cmd}\n{PROMPT} {cmd}"), None);
        w.front(SHELL, &[(SHELL + 9, "agy")]);
        w.tick().await;
        assert_eq!(w.term().await.launch.map(|l| l.state), Some(LaunchState::Starting));
        w.front(SHELL, &[(SHELL, "zsh")]);
        let l = w.watch("agent_exited", |l| l.is_some_and(|l| l.state.is_final())).await.unwrap();
        assert_eq!(l.state, LaunchState::NeedsTerminal { reason: LaunchReason::AgentExited, detail: None, overridable: false, diagnosis: None });
    }

    impl World {
        /// agy started through a wrapper whose process its adapter's test
        /// does not know (`node` in front), `ready` on agy's box.
        async fn wrapped_ready(&self) -> LaunchId {
            self.screen("", None);
            self.launch(1, "agy", false).await.expect("typed");
            self.ctl("fake.set_terminal", json!({"busy": null}));
            let cmd = agy_command();
            self.front(SHELL, &[(SHELL + 9, "node")]);
            self.screen(&format!("{cmd}\n{PROMPT} {cmd}\n{}", agy_start()), None);
            self.watch("ready", |l| l.is_some_and(|l| l.state == LaunchState::Ready)).await.unwrap().id
        }
    }

    /// An agent started through an alias or wrapper, `ready` on its box,
    /// then the shell alone in front while its old box is still on the
    /// screen: the agent ended, `agent_exited`. Before: the launch stayed
    /// `ready` (only the agent's own process counted as the agent there).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_wrapped_agent_that_was_ready_ends_when_the_shell_is_back() {
        let w = world().await;
        w.wrapped_ready().await;
        w.front(SHELL, &[(SHELL, "zsh")]);
        let l = w.watch("agent_exited", |l| l.is_some_and(|l| l.state.is_final())).await.unwrap();
        assert_eq!(l.state, LaunchState::NeedsTerminal { reason: LaunchReason::AgentExited, detail: None, overridable: false, diagnosis: None });
    }

    /// The same, a message sent before the watcher read the shell back:
    /// the old box on the screen passes the screen check, but the shell
    /// alone in front refuses it `not_ready`, also with `force`; nothing
    /// typed. Before: typed into the shell.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_message_is_never_typed_into_the_shell_alone_in_front() {
        let w = world().await;
        let id = w.wrapped_ready().await;
        w.front(SHELL, &[(SHELL, "zsh")]);
        let t = w.public().await;
        for (n, force) in [(1, false), (2, true)] {
            let cmd = CommandId::from(format!("s-{n}"));
            let c = ManagementCommand::LaunchSend(LaunchSend { terminal_id: TerminalId::from("term-1"), launch_id: id.clone(), text: "hello".into(), force });
            let r = w.svc.launch_command(&cmd, &w.rt(), &t, &c, Instant::now()).await;
            w.svc.finish(&t, &cmd, Delivered::Settled);
            let e = r.expect_err("refused");
            assert_eq!(e.details.unwrap()["reason"], "not_ready", "force {force}");
        }
        assert!(w.keys().is_empty(), "nothing typed: {:?}", w.keys());
    }

    /// An agy screen from the adapter's fixtures.
    fn agy_screen(name: &str) -> String {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../yahui-agents/tests/fixtures/screens/agy").join(name);
        std::fs::read_to_string(p).unwrap()
    }

    /// `launch.send` `n` to the launch `id`.
    async fn launch_send(w: &World, n: u32, id: &LaunchId, force: bool) -> Result<ManagementResult, ApiError> {
        let t = w.public().await;
        let cmd = CommandId::from(format!("s-{n}"));
        let c = ManagementCommand::LaunchSend(LaunchSend { terminal_id: TerminalId::from("term-1"), launch_id: id.clone(), text: "hello".into(), force });
        let r = w.svc.launch_command(&cmd, &w.rt(), &t, &c, Instant::now()).await;
        w.svc.finish(&t, &cmd, Delivered::Settled);
        r
    }

    /// A `ready` launch, then an overlay over its box whose dismiss key the
    /// reader names (agy's survey and its Skip, `0`, stand in for omp's
    /// launch notice and its Esc: both read as a menu with such a key). A
    /// waiting message is held back `menu_open`, which may be sent anyway;
    /// sent anyway, the key goes first and, once the empty box is back, the
    /// message. Before: the text was typed into the overlay.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_message_sent_anyway_at_launch_takes_the_overlay_away_first() {
        let w = world().await;
        let id = w.wrapped_ready().await;
        w.ctl("fake.set_screen", json!({"text": agy_screen("survey-native.ansi"), "on_key": [{"key": "0", "text": agy_screen("idle-empty.ansi")}]}));
        let e = launch_send(&w, 1, &id, false).await.unwrap_err();
        let d = e.details.unwrap();
        assert_eq!((d["reason"].as_str(), d["overridable"].as_bool()), (Some("menu_open"), Some(true)));
        assert!(w.keys().is_empty(), "nothing typed: {:?}", w.keys());
        launch_send(&w, 2, &id, true).await.expect("typed");
        assert_eq!(w.keys(), ["0", "prompt:hello"]);
    }

    /// The same, the overlay still there after its key: refused
    /// `menu_open`, not to be sent anyway again; only the key was pressed.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_message_sent_anyway_at_launch_is_refused_when_the_overlay_stays() {
        let w = world().await;
        let id = w.wrapped_ready().await;
        w.ctl("fake.set_screen", json!({"text": agy_screen("survey-native.ansi")}));
        let e = launch_send(&w, 1, &id, true).await.unwrap_err();
        let d = e.details.unwrap();
        assert_eq!((d["reason"].as_str(), d.get("overridable")), (Some("menu_open"), None));
        assert_eq!(w.keys(), ["0"]);
        assert_eq!(w.term().await.launch.map(|l| l.state), Some(LaunchState::Ready), "nothing sent: still waiting for a message");
    }

    // An agent started by hand that waits for its first message.

    /// agy started by hand (a real process stands in for it): ended when
    /// dropped.
    struct ByHand(std::process::Child);
    impl Drop for ByHand {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    impl World {
        /// agy started by hand in term-1: the backend names it and lists
        /// its process (argv0 `agy`) in the foreground. The binder's probe
        /// finds it waiting for its first message.
        async fn by_hand(&self) -> ByHand {
            let agy = ByHand(std::process::Command::new("sleep").arg("60").spawn().unwrap());
            let pid = agy.0.id();
            self.ctl("fake.set_terminal", json!({"agent": "agy", "pid": pid, "foreground": [{"pid": pid, "name": "agy", "argv0": "agy"}]}));
            let t = self.until("named", |t| t.agent.is_some()).await;
            self.svc.probe(&t).await;
            let b = self.svc.inner.lock().unwrap().bindings.get(&t.id).map(|b| (b.reason, b.process.as_ref().map(|p| p.pid)));
            assert_eq!(b, Some(("awaiting_first_prompt", Some(pid))));
            agy
        }

        /// `launch.send` of `text` through launch `id`.
        async fn send(&self, n: u32, id: &LaunchId, text: &str) -> Result<ManagementResult, ApiError> {
            let t = self.public().await;
            let cmd = CommandId::from(format!("s-{n}"));
            let c = ManagementCommand::LaunchSend(LaunchSend { terminal_id: TerminalId::from("term-1"), launch_id: id.clone(), text: text.into(), force: false });
            let r = self.svc.launch_command(&cmd, &self.rt(), &t, &c, Instant::now()).await;
            self.svc.finish(&t, &cmd, Delivered::Settled);
            r
        }
    }

    /// agy started by hand at its empty input box, after a launch Yahui
    /// typed ended `command_not_found`: nothing is offered until the box
    /// has held for the ready hold, then a `ready` launch; `launch.send`
    /// types the message; the session bound, the launch is over.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_agent_started_by_hand_at_its_box_is_offered_ready() {
        let w = world_with(Duration::from_millis(600)).await;
        w.screen(PROMPT, None);
        w.launch(1, "codex", false).await.expect("typed");
        w.screen(&format!("{PROMPT} codex\nzsh: command not found: codex\n{PROMPT}"), None);
        let typed = w.watch("not found", |l| l.is_some_and(|l| l.state.is_final())).await.unwrap();

        let _agy = w.by_hand().await;
        w.screen(&agy_start(), None);
        w.tick().await;
        let t = w.public().await;
        let adopted = w.svc.inner.lock().unwrap().launches.get(&t).map(|l| (l.id.clone(), l.adopted.is_some()));
        assert!(adopted.as_ref().is_some_and(|(id, by_hand)| *id != typed.id && *by_hand), "{adopted:?}");
        assert_eq!(w.term().await.launch, None, "nothing offered before the hold");
        let l = w.watch("ready", |l| l.is_some_and(|l| l.state == LaunchState::Ready)).await.unwrap();
        assert_eq!((l.agent.as_str(), &l.id), ("agy", &adopted.unwrap().0));
        // Before any session exists, the model its box's footer shows.
        let model = |v: &str| yahui_protocol::agent::Setting { category: yahui_protocol::agent::SettingCategory::Model, value: v.into(), label: None, observed_at: None };
        assert_eq!(l.settings, vec![model("router/codex/gpt-6-luna:low")]);

        w.send(1, &l.id, "hello").await.expect("typed");
        assert_eq!(w.keys().last().unwrap(), "prompt:hello");
        w.ctl("fake.set_terminal", json!({"reported": {"agent": "agy", "kind": "id", "value": "00000000-0000-4000-8000-000000000002"}}));
        w.svc.probe(&w.term().await).await;
        w.engine.republish();
        let after = w.term().await;
        assert!(bound(&after), "{:?} {:?}", after.chat_binding, after.launch);
        assert!(w.svc.inner.lock().unwrap().launches.is_empty());
    }

    /// agy started by hand on a screen that offers nothing (its sign-in, a
    /// screen the adapter does not know): no launch is published, not even
    /// after the time that makes a typed launch `screen_unknown`. Its box
    /// later: `ready`.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_agent_started_by_hand_offers_nothing_on_other_screens() {
        let w = world().await;
        let _agy = w.by_hand().await;
        let t = w.public().await;
        let sign_in = include_str!("../../yahui-agents/tests/fixtures/screens/agy/launch-signed-out.txt");
        let unknown = "  Something new 9.9\n\n  >> not a box we know\n";
        for (screen, during) in [(sign_in, Duration::from_millis(600)), (unknown, track::UNKNOWN_LIMIT + Duration::from_secs(1))] {
            w.screen(screen, None);
            let from = Instant::now();
            while from.elapsed() < during {
                w.tick().await;
                assert_eq!(w.term().await.launch, None);
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            assert!(w.svc.inner.lock().unwrap().launches.contains_key(&t), "read, not published");
        }
        w.screen(&agy_start(), None);
        w.watch("ready", |l| l.is_some_and(|l| l.state == LaunchState::Ready)).await;
    }

    /// The process of an agent started by hand ends: its launch is removed
    /// (no `agent_exited` card) and not made again.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_agent_started_by_hand_that_ends_leaves_no_card() {
        let w = world().await;
        let agy = w.by_hand().await;
        w.screen(&agy_start(), None);
        w.watch("ready", |l| l.is_some_and(|l| l.state == LaunchState::Ready)).await;
        drop(agy);
        w.screen(PROMPT, None);
        w.watch("removed", |l| {
            assert!(!l.is_some_and(|l| matches!(l.state, LaunchState::NeedsTerminal { .. })), "{l:?}");
            l.is_none()
        })
        .await;
        for _ in 0..5 {
            w.tick().await;
        }
        assert!(w.svc.inner.lock().unwrap().launches.is_empty());
        assert_eq!(w.term().await.launch, None);
    }

    /// agy started by hand in a folder it does not trust yet: its trust
    /// ask is offered (`asking`) and answered by its keys; then its box.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_agent_started_by_hand_offers_its_trust_ask() {
        let w = world().await;
        let _agy = w.by_hand().await;
        let trust = include_str!("../../yahui-agents/tests/fixtures/screens/agy/folder-trust.ansi");
        w.ctl("fake.set_screen", json!({"text": trust, "on_key": [{"key": "enter", "text": agy_start()}]}));
        let l = w.watch("asking", |l| l.is_some_and(|l| l.state.word() == "asking")).await.unwrap();
        let LaunchState::Asking { ask } = &l.state else { unreachable!() };
        assert_eq!(ask.kind, RequestKind::Trust);
        let a = w.answer(1, &l.id, &ask.id, "o1").await.unwrap();
        assert_eq!((a.outcome, a.confirmed), (AnswerOutcome::Sent, Some(true)));
        assert_eq!(w.keys(), ["enter"]);
        w.watch("ready", |l| l.is_some_and(|l| l.state == LaunchState::Ready)).await;
    }

    // Codex's launch asks (`launch.answer`): each option with exactly the
    // keys its form states.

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

    /// The options of an ask chosen in the terminal only (`in_terminal`).
    fn in_terminal(r: &Request) -> Vec<&str> {
        r.options.iter().filter(|o| o.in_terminal == Some(true)).map(|o| o.id.as_str()).collect()
    }

    /// Codex's launch asks whose rows are answered by the arrows to them
    /// and Enter (the cursor on the first), and whose first option is
    /// chosen in the terminal: refused `answer_in_terminal`, nothing
    /// pressed. The hook prompt (0.177): "Review hooks" opens Codex's hooks
    /// list, which Yahui does not drive. Codex's update menu: "Update now"
    /// installs. Before: "Review hooks" answered by Enter; the update menu
    /// passed with Esc, never asked.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn codex_asks_answer_their_rows_and_leave_the_first_to_the_terminal() {
        let w = world().await;
        w.codex().await;
        let update = hooks::fixture("launch-update.txt");
        let cases = [
            (hooks::prompt(0), "Hooks need review", RequestKind::Trust, pairs(&[("o1", "other"), ("o2", "allow_always"), ("o3", "skip")])),
            (update, "Update available! 0.170.0 -> 0.171.0", RequestKind::Update, pairs(&[("o1", "other"), ("o2", "skip"), ("o3", "skip")])),
        ];
        let mut n = 0;
        for (screen, title, kind, want) in cases {
            for (option, keys) in [("o2", vec!["down", "enter"]), ("o3", vec!["down", "down", "enter"]), ("o1", vec![])] {
                n += 1;
                let (launch, ask) = w.asks(json!({"text": screen, "after": ""}), title).await;
                assert_eq!((&ask.kind, offered(&ask), in_terminal(&ask)), (&kind, want.clone(), vec!["o1"]), "{title}");
                let before = w.keys().len();
                let a = w.answer(n, &launch, &ask.id, option).await;
                if option == "o1" {
                    assert_eq!(a.unwrap_err().details.unwrap()["reason"], "answer_in_terminal", "{title}");
                } else {
                    let a = a.unwrap();
                    assert_eq!((a.outcome, a.confirmed), (AnswerOutcome::Sent, Some(true)), "{title} {option}");
                }
                assert_eq!(w.keys()[before..], keys, "{title} {option}");
            }
        }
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

    /// Stands in for Codex on its background server: a process that holds
    /// no record (its own process group, killed whole).
    struct ServerTui(std::process::Child);
    impl Drop for ServerTui {
        fn drop(&mut self) {
            unsafe {
                libc::kill(-(self.0.id() as i32), libc::SIGKILL);
            }
            let _ = self.0.wait();
        }
    }

    /// Codex on its background server holds no record of its own, so no
    /// probe binds the terminal Yahui started it in. Once the launch's
    /// first message (`launch.send`) has had its turn (the status working,
    /// then done), the source runs the session check once by itself: the
    /// panel names the session, the terminal is bound to it, the launch is
    /// over. Only once: the check that found nothing is not run again.
    /// Before: the terminal stayed `awaiting_first_prompt`, the launch
    /// `ready`, until the user checked by hand.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_first_message_of_a_launch_ends_in_a_session_check() {
        use std::os::unix::process::CommandExt;
        const SESSION: &str = "00000000-0000-4000-8000-000000000001";
        let codex = |name: &str| std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../yahui-agents/tests/fixtures/screens/codex").join(name)).unwrap();
        let panel = |w: &World| {
            w.ctl("fake.set_screen", json!({"text": codex("idle-empty.ansi"), "after": codex("v175-status-overview.ansi"), "on_key": [
                {"key": "right", "text": codex("v175-status-session.ansi")},
                {"key": "esc", "text": codex("idle-empty.ansi")},
            ]}));
        };
        let checks = |w: &World| w.keys().iter().filter(|k| *k == "prompt:/status").count();
        for record in [true, false] {
            let w = world().await;
            w.codex().await;
            w.screen(&codex("idle-empty.ansi"), None);
            let l = w.watch("ready", |l| l.is_some_and(|l| l.state == LaunchState::Ready)).await.unwrap();
            let tui = ServerTui(std::process::Command::new("sh").args(["-c", "sleep 120 & wait"]).process_group(0).spawn().unwrap());
            let home = w._dir.path().to_string_lossy().into_owned();
            w.ctl("fake.set_terminal", json!({"agent": "codex", "pid": tui.0.id(), "cwd": home, "status": "idle"}));
            let awaiting = |t: &Terminal| matches!(&t.chat_binding, ChatBinding::Unavailable { reason, .. } if reason == "awaiting_first_prompt");
            for _ in 0..300 {
                w.tick().await;
                if awaiting(&w.term().await) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            assert!(awaiting(&w.term().await), "{:?}", w.term().await.chat_binding);
            let t = w.public().await;
            let send = ManagementCommand::LaunchSend(LaunchSend { terminal_id: TerminalId::from("term-1"), launch_id: l.id.clone(), text: "hello".into(), force: false });
            w.svc.launch_command(&CommandId::from("s-1"), &w.rt(), &t, &send, Instant::now() + Duration::from_secs(5)).await.expect("typed");
            w.svc.finish(&t, &CommandId::from("s-1"), Delivered::Settled);
            // Its turn: the record written, the agent working, then done.
            if record {
                let sessions = w._dir.path().join(".codex/sessions/2026/01/01");
                std::fs::create_dir_all(&sessions).unwrap();
                let meta = format!("{{\"type\":\"session_meta\",\"payload\":{{\"id\":\"{SESSION}\",\"source\":\"cli\"}}}}\n");
                std::fs::write(sessions.join(format!("rollout-2026-01-01T00-00-00-{SESSION}.jsonl")), meta).unwrap();
            }
            w.ctl("fake.set_terminal", json!({"status": "working"}));
            for _ in 0..3 {
                w.tick().await;
            }
            assert_eq!(checks(&w), 0, "no check while the agent works");
            panel(&w);
            w.ctl("fake.set_terminal", json!({"status": "done"}));
            if record {
                let bound_now = w.watch("bound by the check", |l| l.is_none()).await;
                assert!(bound_now.is_none());
                let t = w.term().await;
                assert!(bound(&t), "{:?}", t.chat_binding);
                assert_eq!(w.svc.inner.lock().unwrap().bindings[&t.id].reason, "session_panel");
            } else {
                for _ in 0..40 {
                    w.tick().await;
                    if checks(&w) > 0 && w.svc.inner.lock().unwrap().gates.is_empty() {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
                // No record: nothing bound, the remedy stays; not again.
                panel(&w);
                for _ in 0..5 {
                    w.tick().await;
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
                let t = w.term().await;
                assert!(matches!(&t.chat_binding, ChatBinding::Unavailable { reason, .. } if reason == "awaiting_first_prompt"), "{:?}", t.chat_binding);
                assert_eq!(t.launch.map(|l| l.state), Some(LaunchState::Ready));
            }
            assert_eq!(checks(&w), 1, "the check ran once (record: {record})");
            drop(tui);
        }
    }

    const FIRST: &str = "00000000-0000-4000-8000-000000000001";
    const SECOND: &str = "00000000-0000-4000-8000-000000000002";

    /// A launched Codex on its background server, ready and waiting for
    /// its first message (a process holding no record, started in the
    /// directory returned), and that message sent with `launch.send`.
    async fn server_codex_prompted(w: &World, text: &str) -> (ServerTui, String) {
        let (tui, work, launch) = server_codex_ready(w).await;
        send_first(w, &launch, text).await;
        (tui, work)
    }

    /// The launch's first message `text` (`launch.send`), typed.
    async fn send_first(w: &World, launch: &LaunchId, text: &str) {
        let t = w.public().await;
        let send = ManagementCommand::LaunchSend(LaunchSend { terminal_id: TerminalId::from("term-1"), launch_id: launch.clone(), text: text.into(), force: false });
        w.svc.launch_command(&CommandId::from("s-1"), &w.rt(), &t, &send, Instant::now() + Duration::from_secs(5)).await.expect("typed");
        w.svc.finish(&t, &CommandId::from("s-1"), Delivered::Settled);
    }

    /// [`server_codex_prompted`] up to its first message: the launch ready,
    /// its process in front holding no record, its directory, the launch.
    async fn server_codex_ready(w: &World) -> (ServerTui, String, LaunchId) {
        use std::os::unix::process::CommandExt;
        w.codex().await;
        w.screen(&codex_screen("idle-empty.ansi"), None);
        let l = w.watch("ready", |l| l.is_some_and(|l| l.state == LaunchState::Ready)).await.unwrap();
        let work = w._dir.path().join("work");
        std::fs::create_dir_all(&work).unwrap();
        let work = std::fs::canonicalize(&work).unwrap().to_string_lossy().into_owned();
        let tui = ServerTui(std::process::Command::new("sh").args(["-c", "sleep 120 & wait"]).current_dir(&work).process_group(0).spawn().unwrap());
        w.ctl("fake.set_terminal", json!({"agent": "codex", "pid": tui.0.id(), "cwd": work, "status": "idle"}));
        for _ in 0..300 {
            w.tick().await;
            if matches!(&w.term().await.chat_binding, ChatBinding::Unavailable { reason, .. } if reason == "awaiting_first_prompt") {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        (tui, work, l.id)
    }

    /// The agent in term-1 started before the source: the source's start
    /// moved past its process's start (the fake agent starts after the
    /// service). Takes effect for the next adoption.
    fn source_started_after_agent(w: &World) {
        w.svc.inner.lock().unwrap().source_start = SystemTime::now() + Duration::from_secs(1);
    }

    /// The adoption hold before the session check of an agent started
    /// before the source ([`ADOPTION_CHECK_HOLD`]) is `hold`, for the next
    /// adoption.
    fn adoption_hold(w: &World, hold: Duration) {
        w.svc.inner.lock().unwrap().adoption_check_hold = hold;
    }

    /// Codex's empty input box; after `/status` its panel, the Session tab
    /// on →, the box again on Esc.
    fn status_panel(w: &World) {
        w.ctl("fake.set_screen", json!({"text": codex_screen("idle-empty.ansi"), "after": codex_screen("v175-status-overview.ansi"), "on_key": [
            {"key": "right", "text": codex_screen("v175-status-session.ansi")},
            {"key": "esc", "text": codex_screen("idle-empty.ansi")},
        ]}));
    }

    fn status_checks(w: &World) -> usize {
        w.keys().iter().filter(|k| *k == "prompt:/status").count()
    }

    /// A source joining an idle daemon-backed TUI that started before it
    /// missed every turn. Adoption must recover the panel's session without
    /// a new prompt.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn adopted_idle_agent_recovers_existing_session() {
        let w = world().await;
        let (_tui, work, _) = server_codex_ready(&w).await;
        source_started_after_agent(&w);
        adoption_hold(&w, Duration::ZERO);
        const SESSION: &str = "00000000-0000-4000-8000-000000000001";
        server_rollout(&w, SESSION, &work, "an existing conversation");
        server_rollout(&w, SECOND, &work, "another session in the same directory");
        let t = w.public().await;
        w.svc.inner.lock().unwrap().launches.remove(&t);
        status_panel(&w);
        let mut terminal = w.term().await;
        for _ in 0..200 {
            w.tick().await;
            terminal = w.term().await;
            if bound(&terminal) { break; }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(bound(&terminal), "{:?}", terminal.chat_binding);
        assert!(terminal.launch.is_none());
        assert_eq!(bound_to(&w, &t), ("session_panel", Some(SESSION.into())));
        assert_eq!(status_checks(&w), 1);
    }

    /// A Codex started by hand while the source runs, in a terminal it had
    /// already seen, had no turn the source missed: adopted, `ready`, idle
    /// with an empty box, it gets nothing typed and the terminal waits for
    /// its first message. Before: `/status` was typed as soon as its box
    /// was ready, when the user is about to type.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_agent_started_while_the_source_runs_gets_no_check_at_adoption() {
        let w = world().await;
        let (_tui, _, _) = server_codex_ready(&w).await;
        let t = w.public().await;
        w.svc.inner.lock().unwrap().launches.remove(&t);
        status_panel(&w);
        let before = w.keys();
        for _ in 0..60 {
            w.tick().await;
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let terminal = w.term().await;
        assert_eq!(w.keys(), before, "nothing typed");
        assert!(awaiting(&terminal), "{:?}", terminal.chat_binding);
        assert_eq!(terminal.launch.map(|l| l.state), Some(LaunchState::Ready), "adopted and ready");
        assert!(w.svc.inner.lock().unwrap().adoption_checks.is_empty());
    }

    /// An agent started before the source whose check bound nothing (the
    /// panel names a session with no record): its launch removed, as after
    /// offering nothing for the lost hold, and adopted again in the same run
    /// gets no second check. Before: every adoption typed `/status` again.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_agent_adopted_again_in_the_same_run_is_not_checked_again() {
        let w = world().await;
        let (_tui, _, _) = server_codex_ready(&w).await;
        source_started_after_agent(&w);
        adoption_hold(&w, Duration::ZERO);
        let t = w.public().await;
        for round in 0..2 {
            w.svc.inner.lock().unwrap().launches.remove(&t);
            status_panel(&w);
            for _ in 0..60 {
                w.tick().await;
                if round == 0 && status_checks(&w) == 1 && w.svc.inner.lock().unwrap().gates.is_empty() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            for _ in 0..5 {
                w.tick().await;
            }
            let terminal = w.term().await;
            assert!(awaiting(&terminal), "round {round}: {:?}", terminal.chat_binding);
            assert_eq!(terminal.launch.map(|l| l.state), Some(LaunchState::Ready), "round {round}: adopted");
            assert_eq!(status_checks(&w), 1, "round {round}: one check in the run");
        }
    }

    /// An agent started before the source that another path binds while
    /// its adopted launch is in the adoption hold (bound here as the
    /// agent's server binds it, `server_start`) is never typed into, also
    /// after the hold. Before: `/status` was typed as soon as the launch was
    /// `ready`, though the terminal was bound without it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_agent_bound_within_the_adoption_hold_is_never_typed_into() {
        const HOLD: Duration = Duration::from_millis(1500);
        let w = world().await;
        let (_tui, work, _) = server_codex_ready(&w).await;
        source_started_after_agent(&w);
        adoption_hold(&w, HOLD);
        const SESSION: &str = "00000000-0000-4000-8000-000000000001";
        server_rollout(&w, SESSION, &work, "an existing conversation");
        let t = w.public().await;
        w.svc.inner.lock().unwrap().launches.remove(&t);
        status_panel(&w);
        let before = w.keys();
        for _ in 0..200 {
            w.tick().await;
            if w.term().await.launch.is_some_and(|l| l.state == LaunchState::Ready) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(w.term().await.launch.map(|l| l.state), Some(LaunchState::Ready), "adopted and ready");
        let (def, process) = {
            let inner = w.svc.inner.lock().unwrap();
            let b = &inner.bindings[&t];
            (b.agent, b.process.clone().unwrap())
        };
        // What the server path does (`bind_server`): the record located, the
        // thread bound with its proof.
        let path = (def.locate)(SESSION, w.svc.cfg.env.as_ref().unwrap());
        assert!(path.is_some(), "the record is there");
        assert!(w.svc.bind_checked(&t, def, &process, SESSION, path, Default::default(), Some(yahui_agents::server::SERVER_START)).is_some());
        let from = Instant::now();
        while from.elapsed() < HOLD + Duration::from_secs(2) {
            w.tick().await;
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(w.keys(), before, "nothing typed");
        assert!(bound(&w.term().await));
        assert_eq!(bound_to(&w, &t), (yahui_agents::server::SERVER_START, Some(SESSION.into())));
        assert!(w.svc.inner.lock().unwrap().adoption_checks.is_empty(), "no check ran");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn adopted_session_recovery_waits_for_an_idle_empty_box_and_checks_once() {
        let w = world().await;
        let (_tui, _, _) = server_codex_ready(&w).await;
        source_started_after_agent(&w);
        adoption_hold(&w, Duration::ZERO);
        let t = w.public().await;
        w.svc.inner.lock().unwrap().launches.remove(&t);
        let before = w.keys();
        for (status, screen) in [("working", "idle-empty.ansi"), ("idle", "draft.ansi"), ("idle", "v175-status-overview.ansi")] {
            w.ctl("fake.set_terminal", json!({"status": status}));
            w.screen(&codex_screen(screen), None);
            for _ in 0..4 {
                w.tick().await;
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            assert_eq!(w.keys(), before, "must not type with {status}/{screen}");
        }
        // The panel names a session whose record is not available. This
        // must leave it unbound, not poll the panel or consume the later
        // launch.send fallback.
        status_panel(&w);
        for _ in 0..200 {
            w.tick().await;
            let finished = {
                let inner = w.svc.inner.lock().unwrap();
                !inner.adoption_checks.is_empty() && inner.gates.is_empty()
            };
            if finished && status_checks(&w) > 0 { break; }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        for _ in 0..10 { w.tick().await; }
        assert!(awaiting(&w.term().await));
        assert_eq!(status_checks(&w), 1);
        let inner = w.svc.inner.lock().unwrap();
        let process = inner.bindings[&t].process.clone().unwrap();
        assert!(inner.adoption_checks.contains(&process));
        assert!(!inner.launches[&t].checked, "a later sent message retains its fallback check");
    }

    fn codex_screen(name: &str) -> String {
        std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../yahui-agents/tests/fixtures/screens/codex").join(name)).unwrap()
    }

    /// The rollout Codex's background server writes when the first turn
    /// starts (0.177.3's shape: the thread's meta, then the user message).
    fn server_rollout(w: &World, id: &str, cwd: &str, text: &str) {
        let sessions = w._dir.path().join(".codex/sessions/2026/01/02");
        std::fs::create_dir_all(&sessions).unwrap();
        let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_millis() as i64;
        let meta = json!({"type": "session_meta", "payload": {"id": id, "timestamp": yahui_agents::agents::rfc3339_from_unix_ms(now), "cwd": cwd, "source": "vscode", "originator": "codex-tui"}});
        let user = json!({"type": "event_msg", "payload": {"type": "item_completed", "item": {"type": "UserMessage", "id": "um-1", "content": [{"type": "text", "text": text}]}}});
        std::fs::write(sessions.join(format!("rollout-2026-01-02T00-00-00-{id}.jsonl")), format!("{meta}\n{user}\n")).unwrap();
    }

    /// Codex on its background server: the launch's first message is found
    /// in the record the server writes when the turn starts (begun after
    /// the launch, in the agent's directory, that message first), and the
    /// terminal is bound to it while the turn still runs, with nothing
    /// typed (`launch_prompt`); the launch is over. The binding is kept
    /// over a restart of the source like a panel binding. Before: the
    /// terminal stayed `awaiting_first_prompt` until the turn was over and
    /// the session check had typed `/status`.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_first_message_of_a_launch_binds_its_session_while_the_turn_runs() {
        let w = world().await;
        let (tui, work) = server_codex_prompted(&w, "reply with ok").await;
        server_rollout(&w, FIRST, &work, "reply with ok");
        w.ctl("fake.set_terminal", json!({"status": "working"}));
        let mut t = w.term().await;
        for _ in 0..300 {
            w.tick().await;
            t = w.term().await;
            if bound(&t) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(bound(&t), "{:?}", t.chat_binding);
        assert!(t.launch.is_none(), "the launch is over");
        assert_eq!(t.status.map(|s| s.known_state()), Some(KnownState::Working), "bound while the turn runs");
        assert!(w.keys().iter().all(|k| k != "prompt:/status"), "nothing typed: {:?}", w.keys());
        let (reason, conv) = {
            let inner = w.svc.inner.lock().unwrap();
            let b = &inner.bindings[&t.id];
            (b.reason, inner.convs[b.conversation.as_ref().unwrap()].session_id.clone())
        };
        assert_eq!((reason, conv.as_str()), (verify::LAUNCH_PROMPT, FIRST));

        // A restart of the source: bound again with the same proof.
        let again = AgentService::new(w.engine.clone(), w.svc.cfg.clone());
        for _ in 0..30 {
            again.probe(&w.engine.terminal(t.id.as_str()).unwrap()).await;
            if again.inner.lock().unwrap().bindings.get(&t.id).is_some_and(|b| b.token.is_some()) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(again.inner.lock().unwrap().bindings.get(&t.id).map(|b| b.reason), Some(verify::LAUNCH_PROMPT));
        drop(tui);
    }

    /// Two sessions began with the same first message in the same
    /// directory (another client of the same server, its message sent just
    /// before this one: its record comes first): the one found before
    /// [`PROMPT_SETTLE`] is not bound, then two are found and neither is;
    /// the session check at the turn's end binds the one the panel names.
    /// Before: the first record found alone was bound, the other client's.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn two_sessions_begun_with_the_first_message_leave_it_to_the_check() {
        let w = world().await;
        let (tui, work) = server_codex_prompted(&w, "reply with ok").await;
        server_rollout(&w, SECOND, &work, "reply with ok");
        w.ctl("fake.set_terminal", json!({"status": "working"}));
        for _ in 0..3 {
            w.tick().await;
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(matches!(&w.term().await.chat_binding, ChatBinding::Unavailable { reason, .. } if reason == "awaiting_first_prompt"));
        server_rollout(&w, FIRST, &work, "reply with ok");
        for _ in 0..150 {
            w.tick().await;
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(matches!(&w.term().await.chat_binding, ChatBinding::Unavailable { reason, .. } if reason == "awaiting_first_prompt"));
        w.ctl("fake.set_screen", json!({"text": codex_screen("idle-empty.ansi"), "after": codex_screen("v175-status-overview.ansi"), "on_key": [
            {"key": "right", "text": codex_screen("v175-status-session.ansi")},
            {"key": "esc", "text": codex_screen("idle-empty.ansi")},
        ]}));
        w.ctl("fake.set_terminal", json!({"status": "done"}));
        assert!(w.watch("bound by the check", |l| l.is_none()).await.is_none());
        let t = w.term().await;
        assert!(bound(&t), "{:?}", t.chat_binding);
        assert_eq!(w.svc.inner.lock().unwrap().bindings[&t.id].reason, verify::SESSION_PANEL);
        assert_eq!(w.keys().iter().filter(|k| *k == "prompt:/status").count(), 1);
        drop(tui);
    }

    /// Codex on its background server, with Yahui attached to that server
    /// (a fake one; the process's environment and its client link are a
    /// fake operating system's): the launch's first message binds by its
    /// keystroke (the thread that turned active right after the Enter,
    /// holding the message), not by the lookup in the records, although
    /// the record the lookup would find is there. Without the activation
    /// nothing binds during the turn: the lookup is not used for a message
    /// the keystroke match checked. (Without a server path the lookup binds:
    /// `the_first_message_of_a_launch_binds_its_session_while_the_turn_runs`.)
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_first_message_of_a_launch_on_a_server_binds_by_its_keystroke() {
        use crate::fake::app_server::{status_json, AppServer, Script};
        let _ = std::fs::remove_file("/private/tmp/yahui-test/server-bind/launch-key/home/app-server-control/app-server-control.sock");
        let _ = std::fs::remove_file("/private/tmp/yahui-test/server-bind/launch-none/home/app-server-control/app-server-control.sock");
        for (home, activation) in [("/private/tmp/yahui-test/server-bind/launch-key/home", true), ("/private/tmp/yahui-test/server-bind/launch-none/home", false)] {
            let home = std::path::Path::new(home);
            let script = Script {
                user_agent: "codex-tui/0.177.3 (Mac OS 15.0; arm64) unknown (codex-tui; 0.177.3)".into(),
                home: home.into(),
                turns: [(FIRST.to_owned(), vec![Some("reply with ok".to_owned())])].into(),
                ..Script::default()
            };
            let srv = AppServer::start(home, &(yahui_agents::codex_server::SERVER.socket)(home), script);
            let w = world_os(Duration::from_millis(200), AgentConfig::default().bind_interval, Some(server_os(home))).await;
            let (tui, work, launch) = server_codex_ready(&w).await;
            attached(&w, home).await;
            server_rollout(&w, FIRST, &work, "reply with ok");
            send_first(&w, &launch, "reply with ok").await;
            if activation {
                tokio::time::sleep(Duration::from_millis(50)).await;
                srv.notify("thread/status/changed", json!({"threadId": FIRST, "status": status_json("active")}));
            }
            w.ctl("fake.set_terminal", json!({"status": "working"}));
            let mut t = w.term().await;
            for _ in 0..150 {
                w.tick().await;
                t = w.term().await;
                if !matches!(&t.chat_binding, ChatBinding::Unavailable { .. }) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            let reason = w.svc.inner.lock().unwrap().bindings[&t.id].reason;
            if activation {
                assert!(bound(&t), "{:?}", t.chat_binding);
                assert!(matches!(&t.chat_binding, ChatBinding::Bound { session_id: Some(id), .. } if id == FIRST));
                assert_eq!(reason, yahui_agents::server::KEYSTROKE);
                assert_eq!(srv.turns_asked(), [FIRST]);
            } else {
                assert!(matches!(&t.chat_binding, ChatBinding::Unavailable { reason, .. } if reason == "awaiting_first_prompt"), "{:?}", t.chat_binding);
            }
            assert!(w.keys().iter().all(|k| k != "prompt:/status"), "nothing typed: {:?}", w.keys());
            drop(tui);
        }
    }

    /// The operating system as the source reads it for the agents'
    /// background servers: every process a client of the server of agent
    /// home `home`, started 10 s ago (no thread appears in its start
    /// window), in a directory of its own.
    fn server_os(home: &std::path::Path) -> crate::agent::attach::Os {
        let env = vec![format!("CODEX_HOME={}", home.display())];
        let started = crate::agent::attach::now_ms() - 10_000;
        crate::agent::attach::Os {
            args_env: Arc::new(move |_| Some((vec!["codex".into()], env.clone()))),
            client_of: Arc::new(|_, _| true),
            // SAFETY: getuid cannot fail.
            uid: unsafe { libc::getuid() },
            start_ms: Arc::new(move |_| Some(started)),
            cwd: Arc::new(|_| Some("/Users/example/project".into())),
        }
    }

    /// Rounds of the binder until the source is attached to `home`'s server.
    async fn attached(w: &World, home: &std::path::Path) {
        for _ in 0..100 {
            w.svc.bind_tick().await;
            if w.svc.attach.with_facts(home, |_| ()).is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(w.svc.attach.with_facts(home, |_| ()).is_some(), "attached");
    }

    fn awaiting(t: &Terminal) -> bool {
        matches!(&t.chat_binding, ChatBinding::Unavailable { reason, .. } if reason == "awaiting_first_prompt")
    }

    /// A turn of the agent as the terminal's status shows it (`working`,
    /// read by the watcher), then `end` (`idle` or `done`), then the
    /// watcher's rounds until `f` holds for term-1 (3 s at most).
    async fn turn(w: &World, end: &str, f: impl Fn(&Terminal) -> bool) -> Terminal {
        w.ctl("fake.set_terminal", json!({"status": "working"}));
        for _ in 0..3 {
            w.tick().await;
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(awaiting(&w.term().await), "nothing bound while the turn runs: {:?}", w.term().await.chat_binding);
        w.ctl("fake.set_terminal", json!({"status": end}));
        let mut t = w.term().await;
        for _ in 0..150 {
            w.tick().await;
            t = w.term().await;
            if f(&t) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        t
    }

    /// Terminal `t`'s binding reason and bound session.
    fn bound_to(w: &World, t: &TerminalId) -> (&'static str, Option<String>) {
        let inner = w.svc.inner.lock().unwrap();
        let b = &inner.bindings[t];
        (b.reason, b.conversation.as_ref().map(|c| inner.convs[c].session_id.clone()))
    }

    /// A launched Codex on its background server whose first message is
    /// typed in the terminal, not sent through the launch: once that turn
    /// is over, the terminal is bound to the one session begun since the
    /// launch in the agent's directory with a user message (`launch_prompt`),
    /// nothing typed, the launch over. Without a server path; and with one
    /// whose start evidence bound nothing, where a record of a thread the
    /// server has not loaded is no candidate. Before: the terminal stayed
    /// `awaiting_first_prompt` and the launch `ready` until a message was
    /// sent from the launch page.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_first_message_typed_in_the_terminal_binds_after_its_turn() {
        use crate::fake::app_server::{AppServer, Script, Thread};
        let _ = std::fs::remove_file("/private/tmp/yahui-test/server-bind/launch-typed/home/app-server-control/app-server-control.sock");
        let home = std::path::Path::new("/private/tmp/yahui-test/server-bind/launch-typed/home");
        for server in [false, true] {
            let thread = |id: &str, status: &str| Thread { id: id.into(), cwd: "/Users/example/project".into(), name: None, status: status.into(), forked_from: None, loaded: status != "notLoaded" };
            let srv = server.then(|| {
                let script = Script {
                    user_agent: "codex-tui/0.178.0 (Mac OS 15.0; arm64) unknown (codex-tui; 0.178.0)".into(),
                    home: home.into(),
                    more: vec![thread(FIRST, "idle"), thread(SECOND, "notLoaded")],
                    ..Script::default()
                };
                AppServer::start(home, &(yahui_agents::codex_server::SERVER.socket)(home), script)
            });
            let w = world_os(Duration::from_millis(200), AgentConfig::default().bind_interval, server.then(|| server_os(home))).await;
            let (tui, work, _launch) = server_codex_ready(&w).await;
            if server {
                attached(&w, home).await;
                // Another client's thread in the directory, no longer loaded.
                server_rollout(&w, SECOND, &work, "something else");
            }
            server_rollout(&w, FIRST, &work, "say ok");
            let t = turn(&w, "idle", bound).await;
            assert!(bound(&t), "server {server}: {:?} {:?}", t.chat_binding, t.launch);
            assert_eq!(bound_to(&w, &t.id), (verify::LAUNCH_PROMPT, Some(FIRST.to_owned())), "server {server}");
            assert!(w.keys().is_empty(), "nothing typed: {:?}", w.keys());
            drop(tui);
            drop(srv);
        }
    }

    /// Two sessions begun since the launch in the agent's directory, each
    /// with a user message, when a turn Yahui did not send ends: nothing is
    /// bound and nothing typed (no session check), the launch stays `ready`.
    /// Once one of them is bound to another terminal, the next turn (the
    /// status turning `done` without a `working` read) binds the other.
    /// Before: nothing was looked up after a turn typed in the terminal.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn two_sessions_after_a_turn_typed_in_the_terminal_bind_nothing() {
        let w = world().await;
        let (tui, work, _launch) = server_codex_ready(&w).await;
        server_rollout(&w, FIRST, &work, "say ok");
        server_rollout(&w, SECOND, &work, "say ok");
        let t = turn(&w, "idle", |_| false).await;
        assert!(awaiting(&t), "{:?}", t.chat_binding);
        assert_eq!(t.launch.map(|l| l.state), Some(LaunchState::Ready));
        assert!(w.keys().is_empty(), "nothing typed: {:?}", w.keys());

        w.svc.inner.lock().unwrap().convs.insert(
            ConversationId::from("c-other"),
            Conv {
                agent: agents::find("codex").unwrap(),
                session_id: SECOND.into(),
                path: None,
                parent: None,
                terminal: Some(TerminalId::from("t-other")),
                binding: None,
                reader: None,
                turn_runs: false,
                signed_out: false,
            },
        );
        w.ctl("fake.set_terminal", json!({"status": "done"}));
        let mut t = w.term().await;
        for _ in 0..150 {
            w.tick().await;
            t = w.term().await;
            if bound(&t) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(bound(&t), "{:?}", t.chat_binding);
        assert_eq!(bound_to(&w, &t.id), (verify::LAUNCH_PROMPT, Some(FIRST.to_owned())));
        assert!(w.keys().is_empty(), "nothing typed: {:?}", w.keys());
        drop(tui);
    }
}
