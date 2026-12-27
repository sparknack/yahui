//! The agent service's session check (`agent.verify_session`,
//! docs/03-agents/03.03-message-representation.md §9): the agent's own
//! command that names the session typed input reaches (Codex `/status`),
//! read on the panel it opens, and the terminal bound to that session when
//! it is exactly one the bound process holds with a record. The user asks
//! for it; a launch runs it once by itself after its first message's turn
//! when nothing else bound the terminal, or, once per agent process, on
//! adopting an idle agent started before the source, whose turns it may
//! have missed (`agent_launch.rs`).
//!
//! # When the check stands
//!
//! A check is kept per terminal ([`Checked`]): the process, the session it
//! named and every main session the process held then. While a proof shows
//! the same process holding the same sessions and the check stands
//! ([`Checked::stands`]), the checked one is the session typed input
//! reaches ([`moved_unless_checked`]): neither the binder nor the
//! admission's fresh proof calls it moved. A proof holding other sessions
//! ends it (the binder drops it). With the same sessions held, a check
//! that no longer stands leaves the session unclear: a menu or picker read
//! in the terminal outside Yahui's own write (`observe`: `/resume`'s
//! picker is how a person switches between sessions the process already
//! holds), or, for a check that tells held sessions apart, a gap in the
//! screen reads longer than [`CHECK_READ_GAP`] (the reads stopped: the
//! source stalled or restarted, so a picker could have come and gone
//! unseen). While such a check stands, the terminal is read every
//! [`super::screen::INPUT_EVERY`] whatever its status and whether or not
//! a client watches its conversation, so neither a turn nor looking at
//! another pane is a gap: the check stands until a menu or picker is
//! read, the held sessions change or the reads stop.
//!
//! # Bounds
//!
//! One check per terminal at a time (the write gate). Keys: the command
//! and its submit key, at most [`SessionCheck::tab_presses`] tab keys and
//! the close key. Reads: one before typing, then one every [`KEY_SETTLE`]
//! while the panel is awaited ([`PANEL_WAIT`] after the command,
//! [`TAB_WAIT`] after a tab key), one before the close key and one after.
//! Then one proof (the terminal's process facts) and one look for the
//! named session's record.
//!
//! # Unheld bindings
//!
//! A terminal whose process holds no record (Codex on its shared
//! background server: the server holds every rollout and lock) is bound
//! to a session its process does not hold, while the same process runs:
//! by the check alone (proof [`SESSION_PANEL`], the session the panel
//! named: one with a record, or on a server path one the process's server
//! reports as a main thread), by a launch's first message found in the agent's records
//! (proof [`LAUNCH_PROMPT`], `agent_launch.rs`), or by what the agent's
//! background server shows (`agent_server_bind.rs`). Inputs then go as on
//! any binding: nothing opens the panel again before them, so without a
//! server a switch inside the terminal (`/new`, `/resume`) is not seen
//! until the user checks again. Such a binding is kept in the state directory ([`UNHELD_FILE`])
//! and bound again, with its proof, after a restart of the source when the
//! probe finds the same process and the session's record still exists
//! ([`AgentService::restore_unheld`]); otherwise it is dropped.

use super::screen::{Quiet, KEY_SETTLE};
use super::*;
use std::collections::BTreeSet;
use yahui_agents::agents::SessionCheck;
use yahui_agents::screen::{InputBox, Screen};

/// How long the panel may take to show after the command (observed: about
/// 0.4 s, also during a turn).
const PANEL_WAIT: Duration = Duration::from_secs(3);
/// How long the panel may take to redraw after a tab key.
const TAB_WAIT: Duration = Duration::from_secs(1);

/// The unheld bindings' file in the source's state directory.
pub const UNHELD_FILE: &str = "unheld-bindings.json";

/// The proof of a binding by the session check alone: the session the
/// agent's panel named.
pub(super) const SESSION_PANEL: &str = "session_panel";
/// The proof of a binding by a launch's first message: the one session the
/// agent's records say began after the launch, in the agent's directory,
/// with that message first ([`yahui_agents::agents::AgentDef::started_with`]).
pub(super) const LAUNCH_PROMPT: &str = "launch_prompt";
/// The two above and the proofs of the agent's background server
/// (`agent_server_bind.rs`).
const UNHELD_PROOFS: [&str; 7] = [
    SESSION_PANEL,
    LAUNCH_PROMPT,
    yahui_agents::server::ARGV_RESUME,
    yahui_agents::server::KEYSTROKE,
    yahui_agents::server::FORK,
    yahui_agents::server::SERVER_START,
    yahui_agents::server::SWITCH,
];

/// Whether a binding's proof binds a session its process does not hold.
pub(super) fn unheld(proof: &str) -> bool {
    UNHELD_PROOFS.contains(&proof)
}

/// An unheld binding as kept over a restart: the terminal, its agent's
/// process, the session and the proof it was bound by.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct Unheld {
    pub terminal_id: TerminalId,
    pub agent: String,
    pub pid: u32,
    pub start: String,
    pub session_id: String,
    pub proof: String,
}

/// The kept unheld bindings whose process still runs (`None`: none kept).
pub(super) fn load_unheld(file: Option<&std::path::Path>) -> HashMap<TerminalId, Unheld> {
    let list: Vec<Unheld> = file.and_then(|f| std::fs::read(f).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    list.into_iter()
        .filter(|p| unheld(&p.proof) && yahui_agents::binding::inspect(p.pid).is_some_and(|x| x.start == p.start))
        .map(|p| (p.terminal_id.clone(), p))
        .collect()
}

/// The longest time between two screen reads of a terminal for a check
/// that tells held sessions apart to stand: the idle read interval
/// ([`super::screen::INPUT_EVERY`], 2 s) with room for a slow read and a
/// busy tick.
pub(super) const CHECK_READ_GAP: Duration = Duration::from_secs(5);

/// A session the user checked on the agent's own panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Checked {
    pub process: ProcessKey,
    pub session: String,
    /// Every main session the process held when it was checked.
    pub held: BTreeSet<String>,
    /// When the terminal's screen was last read since the check (made at
    /// the check); `None`: the check no longer stands (a menu or picker
    /// read in the terminal, or a read after a gap).
    pub read_at: Option<Instant>,
}

impl Checked {
    /// The check tells the checked session apart from others the process
    /// holds (not a binding to a session it does not hold).
    pub(super) fn tells_apart(&self) -> bool {
        self.held.iter().any(|s| *s != self.session)
    }

    /// The check still says which session takes input: no menu or picker
    /// was read since, and, where it tells held sessions apart, the screen
    /// was read no longer than [`CHECK_READ_GAP`] ago (each read after the
    /// check refreshes it; a read after a gap ends it, `observe`).
    pub(super) fn stands(&self, now: Instant) -> bool {
        self.read_at.is_some_and(|at| !self.tells_apart() || now.saturating_duration_since(at) <= CHECK_READ_GAP)
    }

    /// A screen read recorded `now` (`picker`: it showed a menu or picker
    /// outside Yahui's own write; `seen`: it read the screen, not a failed
    /// read): true when this read ends the check.
    pub(super) fn read(&mut self, now: Instant, picker: bool, seen: bool) -> bool {
        if self.read_at.is_none() {
            return false;
        }
        if picker || !self.stands(now) {
            self.read_at = None;
            return true;
        }
        if seen {
            self.read_at = Some(now);
        }
        false
    }

    /// The process holds the sessions it held when `bound` was checked.
    fn holds_same(&self, res: &Resolution, bound: &str) -> bool {
        matches!(res, Resolution::Bound { process, .. } if self.process == *process) && self.session == bound && self.held == held(res)
    }

    /// What a check that no longer stands leaves: the process holds another
    /// session (or, unheld, may be in one), and which takes input is not known.
    pub(super) fn unclear(&self) -> Moved {
        Moved::Unclear(self.held.iter().find(|s| **s != self.session).cloned().unwrap_or_else(|| self.session.clone()))
    }
}

/// Every main session a proof says the process holds.
pub(super) fn held(res: &Resolution) -> BTreeSet<String> {
    match res {
        Resolution::Bound { session, others, .. } => std::iter::once(session.session_id.clone()).chain(others.iter().map(|o| o.session_id.clone())).collect(),
        _ => BTreeSet::new(),
    }
}

/// Whether the process moved off `bound` ([`Resolution::moved_from`]),
/// except where the user checked `bound` and the process holds the same
/// sessions as then: it has not moved while the check stands
/// ([`Checked::stands`] at `now`), and the session is unclear once it does
/// not. The binder and the admission both decide by this.
pub(super) fn moved_unless_checked(res: &Resolution, bound: &str, checked: Option<&Checked>, now: Instant) -> Moved {
    match checked.filter(|c| c.holds_same(res, bound)) {
        Some(c) if c.stands(now) => Moved::No,
        Some(c) => c.unclear(),
        None => res.moved_from(bound),
    }
}

/// Whether the terminal's check is for another process or other sessions
/// than `res` shows for `bound`: it is over.
pub(super) fn check_over(res: &Resolution, bound: &str, checked: Option<&Checked>) -> bool {
    checked.is_some_and(|c| !c.holds_same(res, bound))
}

/// Whether `id` (what the panel named) is exactly a main session `process`
/// holds whose record exists (`has_record`): the newest one, or another
/// whose record says it is a top-level thread. A writer lock without a
/// record, a sub-agent's thread or any other id is not.
pub(super) fn matches_held(res: &Resolution, process: &ProcessKey, id: &str, has_record: impl Fn(&str) -> bool) -> bool {
    let Resolution::Bound { process: p, session, others, .. } = res else { return false };
    let held = session.session_id == id || others.iter().any(|o| o.session_id == id && o.top_level);
    p == process && held && has_record(id)
}

/// Why the check cannot run now, as the capabilities say it (while the
/// session is not clear): `None` = available. The screen as last read
/// under the terminal's status: a draft, a dialog or a menu would take the
/// command; anything else is checked again before typing.
pub(super) fn check_unavailable(t: Option<&Terminal>, rt: Option<&RuntimeView>, gate: Option<&Gate>, obs: Option<&ScreenObs>) -> Option<UnavailableReason> {
    let (Some(t), Some(rt)) = (t, rt) else { return Some(UnavailableReason::NotBound) };
    if !rt.capabilities.iter().any(|k| k == AGENT_INPUT_CAPABILITY) {
        return Some(UnavailableReason::NotSupported);
    }
    if !rt.live {
        return Some(UnavailableReason::Offline);
    }
    match gate {
        Some(Gate::Command(_)) => return Some(UnavailableReason::InputBusy),
        Some(Gate::Cleaning(_)) => return Some(UnavailableReason::OutcomeUnknown),
        None => {}
    }
    let status = t.status.as_ref().map(|s| s.state.clone());
    match obs.filter(|o| o.status == status || o.status.is_none()).map(|o| &o.state) {
        Some(ScreenState::Input { input: InputBox::Draft }) => Some(UnavailableReason::DraftPresent),
        Some(ScreenState::Dialog { .. }) => Some(UnavailableReason::RequestPending),
        Some(ScreenState::Menu { .. }) => Some(UnavailableReason::MenuOpen),
        _ => None,
    }
}

/// The command goes only into the agent's empty input box, read with its
/// styles: typed into a draft, Codex sends `/status …` as a message.
fn refuse_unless_empty(state: &ScreenState) -> Result<(), ApiError> {
    match state {
        ScreenState::Input { input: InputBox::Empty } => Ok(()),
        ScreenState::Input { input: InputBox::Draft } => Err(unavailable(UnavailableReason::DraftPresent, "the agent's input box holds a draft; nothing was typed")),
        ScreenState::Input { .. } => Err(unavailable(UnavailableReason::ScreenUnknown, "the agent's input box cannot be read as empty; nothing was typed")),
        ScreenState::Dialog { .. } => Err(unavailable(UnavailableReason::RequestPending, "the agent asks in a dialog; nothing was typed")),
        ScreenState::Menu { .. } => Err(unavailable(UnavailableReason::MenuOpen, "a menu is open over the agent's input box; nothing was typed")),
        _ => Err(unavailable(UnavailableReason::ScreenUnknown, "the agent's input box is not shown; nothing was typed")),
    }
}

fn not_verified(reason: NotVerifiedReason, session_id: Option<String>) -> VerifySessionResult {
    VerifySessionResult { outcome: VerifyOutcome::NotVerified, reason: Some(reason), session_id, conversation_id: None, binding_token: None }
}

/// After the command was typed, a key that did not go leaves the panel in
/// an unknown state: the gate holds until the user has looked.
fn key_unknown(e: ApiError) -> ApiError {
    api(ApiErrorCode::OutcomeUnknown, format!("a key for the agent's session panel was not delivered ({}); the panel may still be open in the terminal", e.message), Retry::Never)
}

impl AgentService {
    /// Explicit verification before a conversation is known; dispatch owns all keys.
    pub(super) async fn admit_unbound_check(&self, command: &CommandId, p: &CommandSubmitParams, terminal: &TerminalId) -> Result<Admitted, ApiError> {
        let (rt, _) = self.engine.locate(IdKind::Terminal, terminal.as_str())
            .ok_or_else(|| unavailable(UnavailableReason::NotBound, "the terminal is gone"))?;
        if p.target.runtime_id.as_ref().is_some_and(|r| *r != rt.runtime_id)
            || p.preconditions.runtime_epoch.as_ref() != Some(&rt.epoch) {
            return Err(unavailable(UnavailableReason::BindingChanged, "the runtime changed"));
        }
        self.admit_check(command, terminal).await
    }

    /// The check of a terminal whose agent's process holds no session
    /// (`awaiting_first_prompt`) admitted under `command`: the process
    /// proved, the gate held. The user's (`agent.verify_session`) or a
    /// launch's own ([`AgentService::launch_check`]).
    pub(super) async fn admit_check(&self, command: &CommandId, terminal: &TerminalId) -> Result<Admitted, ApiError> {
        let (rt, native) = self.engine.locate(IdKind::Terminal, terminal.as_str())
            .ok_or_else(|| unavailable(UnavailableReason::NotBound, "the terminal is gone"))?;
        if !rt.live { return Err(unavailable(UnavailableReason::Offline, "the runtime is offline")); }
        if !rt.capabilities.iter().any(|c| c == AGENT_INPUT_CAPABILITY) {
            return Err(unavailable(UnavailableReason::NotSupported, "the runtime cannot check an agent"));
        }
        let t = self.engine.terminal(terminal.as_str()).ok_or_else(|| unavailable(UnavailableReason::NotBound, "the terminal is gone"))?;
        let def = t.agent.as_ref().and_then(|a| agents::find(&a.kind))
            .filter(|d| d.session_check.is_some() && d.screen.is_some() && d.input.is_some())
            .ok_or_else(|| unavailable(UnavailableReason::NotSupported, "this agent has no session panel"))?;
        let Some(Resolution::NotStarted { process }) = self.prove(&rt, &native, def, &t).await else {
            return Err(unavailable(UnavailableReason::BindingChanged, "refresh the chat binding and try again"));
        };
        self.apply(terminal, def, Resolution::NotStarted { process: process.clone() });
        {
            let mut inner = self.inner.lock().unwrap();
            if inner.bindings.get(terminal).is_none_or(|b| b.token.is_some() || b.process.as_ref() != Some(&process)) {
                return Err(unavailable(UnavailableReason::BindingChanged, "the terminal already has a chat binding"));
            }
            match inner.gates.get(terminal) {
                Some(Gate::Cleaning(_)) => return Err(unavailable(UnavailableReason::OutcomeUnknown, "resolve the previous operation first")),
                Some(_) => return Err(unavailable(UnavailableReason::InputBusy, "another operation is in progress")),
                None => { inner.gates.insert(terminal.clone(), Gate::Command(command.clone())); }
            }
        }
        self.engine.republish();
        Ok(Admitted {
            runtime_epoch: rt.epoch,
            process: Some(process), terminal: terminal.clone(), session: rt.session, native,
            input: AgentInput::Prompt { text: def.session_check.unwrap().command.into(), submit_key: def.input.unwrap().submit_key },
            images: Vec::new(), answer: None, setting: None, conversation: ConversationId::from(""),
            def: AgentRef(def), reader: def.screen, token: BindingToken::from(""), message: false,
            steer: false, edit: None, force: false, verify: true,
        })
    }

    /// The foreground process and runtime are still the admitted ones (a
    /// check of an unbound terminal or of a panel binding: before the
    /// command and after the panel).
    async fn check_panel_process(&self, adm: &Admitted) -> Result<(), ApiError> {
        let (rt, native) = self.engine.locate(IdKind::Terminal, adm.terminal.as_str())
            .ok_or_else(|| unavailable(UnavailableReason::BindingChanged, "the terminal is gone"))?;
        if !rt.live || rt.epoch != adm.runtime_epoch || rt.session != adm.session || native != adm.native {
            return Err(unavailable(UnavailableReason::BindingChanged, "the runtime changed before session verification"));
        }
        let t = self.engine.terminal(adm.terminal.as_str()).ok_or_else(|| unavailable(UnavailableReason::BindingChanged, "the terminal is gone"))?;
        let same = match self.prove(&rt, &native, adm.def.0, &t).await {
            Some(Resolution::NotStarted { process }) | Some(Resolution::Bound { process, .. }) => adm.process.as_ref() == Some(&process),
            _ => false,
        };
        if same { Ok(()) } else { Err(unavailable(UnavailableReason::BindingChanged, "the foreground agent process changed")) }
    }

    /// `agent.verify_session` (admitted: the binding's process proved, the
    /// gate held). Refused with nothing typed unless the screen shows the
    /// agent's empty input box; then the command, the panel awaited in the
    /// same terminal, its tab keys (each only while the panel shows), the
    /// id read, the close key while the panel still shows; then the
    /// terminal bound to that session if it matches exactly.
    pub async fn verify_session(self: &Arc<Self>, adm: &Admitted) -> Result<VerifySessionResult, ApiError> {
        let (Some(check), Some(reader)) = (adm.def.session_check, adm.reader) else {
            return Err(unavailable(UnavailableReason::NotSupported, "Yahui cannot ask this agent for its session"));
        };
        let panel_check = adm.conversation.as_str().is_empty()
            || self.inner.lock().unwrap().bindings.get(&adm.terminal).is_some_and(|b| unheld(b.reason));
        if panel_check { self.check_panel_process(adm).await?; }
        let status = self.engine.terminal(adm.terminal.as_str()).and_then(|t| t.status).map(|s| s.state);
        let (state, begun) = self.read_screen(&adm.terminal, &adm.session, &adm.native, reader).await?;
        self.observe(&adm.terminal, Some(&adm.token), state.clone(), begun, status.clone(), 0);
        refuse_unless_empty(&state)?;
        let read = {
            // The panel is Yahui's own: no read of it is recorded (it would
            // show as a menu, and end the check this makes).
            let _quiet = Quiet::mark(self, &adm.terminal);
            self.walk_panel(adm, check, reader).await?
        };
        if let Ok((state, begun)) = self.read_screen(&adm.terminal, &adm.session, &adm.native, reader).await {
            self.observe(&adm.terminal, Some(&adm.token), state, begun, status, 0);
        }
        let id = match read {
            Ok(id) => id,
            Err(reason) => {
                info!(terminal = %adm.terminal, reason = reason.as_str(), "session check: no session read");
                return Ok(not_verified(reason, None));
            }
        };
        if panel_check { self.check_panel_process(adm).await?; }
        match self.bind_named(adm, &id).await {
            Some((conversation, token)) => {
                info!(terminal = %adm.terminal, changed = conversation != adm.conversation, "session check: the terminal is bound to the session its agent named");
                Ok(VerifySessionResult { outcome: VerifyOutcome::Verified, reason: None, session_id: Some(id), conversation_id: Some(conversation), binding_token: Some(token) })
            }
            None => {
                info!(terminal = %adm.terminal, "session check: the named session is not one the process holds");
                Ok(not_verified(NotVerifiedReason::NoMatch, Some(id)))
            }
        }
    }

    /// One read of the terminal's screen as the agent's reader saw it.
    async fn read_shown(&self, adm: &Admitted, reader: yahui_agents::screen::Reader) -> Option<Arc<Screen>> {
        self.read_screen(&adm.terminal, &adm.session, &adm.native, reader).await.ok()?;
        self.inner.lock().unwrap().shown.get(&adm.native).cloned()
    }

    /// Reads every [`KEY_SETTLE`] until the panel shows, at most `wait`.
    async fn await_panel(&self, adm: &Admitted, reader: yahui_agents::screen::Reader, check: &SessionCheck, wait: Duration) -> Option<Arc<Screen>> {
        let deadline = Instant::now() + wait;
        loop {
            tokio::time::sleep(KEY_SETTLE).await;
            if let Some(s) = self.read_shown(adm, reader).await.filter(|s| (check.panel)(s)) {
                return Some(s);
            }
            if Instant::now() >= deadline {
                return None;
            }
        }
    }

    /// The command, the panel, the id; the panel closed while it shows.
    /// `Ok(Err(reason))`: no id was read (nothing more pressed once the
    /// panel was not seen).
    async fn walk_panel(&self, adm: &Admitted, check: &'static SessionCheck, reader: yahui_agents::screen::Reader) -> Result<Result<String, NotVerifiedReason>, ApiError> {
        let backend: Arc<dyn Backend> = self.engine.backend().clone();
        let input = AgentInput::Prompt { text: check.command.into(), submit_key: adm.def.input.unwrap().submit_key };
        backend.agent_input(&adm.session, &adm.native, input).await?;
        let Some(mut screen) = self.await_panel(adm, reader, check, PANEL_WAIT).await else {
            return Ok(Err(NotVerifiedReason::PanelNotSeen));
        };
        let mut presses = 0;
        let id = loop {
            if let Some(id) = (check.session)(&screen) {
                break Some(id);
            }
            if presses == check.tab_presses {
                break None;
            }
            backend.agent_input(&adm.session, &adm.native, AgentInput::Key { key: check.next_tab }).await.map_err(key_unknown)?;
            presses += 1;
            match self.await_panel(adm, reader, check, TAB_WAIT).await {
                Some(s) => screen = s,
                None => return Ok(Err(NotVerifiedReason::PanelNotSeen)),
            }
        };
        // The close key only while the panel still shows (it closed on its
        // own otherwise; the key would reach the input box).
        if self.read_shown(adm, reader).await.is_some_and(|s| (check.panel)(&s)) {
            backend.agent_input(&adm.session, &adm.native, AgentInput::Key { key: check.close }).await.map_err(key_unknown)?;
        }
        Ok(id.ok_or(NotVerifiedReason::SessionUnreadable))
    }

    /// Binds the terminal to session `id` when a fresh proof shows the
    /// bound process holding it ([`matches_held`]), or holding none while
    /// `id` has a record or the process's connected server reports it as a
    /// main thread ([`AgentService::server_holds`]: a thread before its
    /// first message has no record), and keeps the check: the conversation
    /// and token it is bound to now.
    async fn bind_named(&self, adm: &Admitted, id: &str) -> Option<(ConversationId, BindingToken)> {
        let (rt, native) = self.engine.locate(IdKind::Terminal, adm.terminal.as_str())?;
        let t = self.engine.terminal(adm.terminal.as_str())?;
        let process = adm.process.clone()?;
        let res = self.prove(&rt, &native, adm.def.0, &t).await?;
        let env = self.cfg.env.clone()?;
        let (def, want) = (adm.def.0, id.to_owned());
        let path = tokio::task::spawn_blocking(move || (def.locate)(&want, &env)).await.ok().flatten();
        let holds_none = matches!(&res, Resolution::NotStarted { process: p } if *p == process);
        let panel_only = holds_none && (path.is_some() || self.server_holds(&adm.terminal, &process, id).await);
        if !panel_only && !matches_held(&res, &process, id, |_| path.is_some()) {
            return None;
        }
        self.bind_checked(&adm.terminal, def, &process, id, path, held(&res), panel_only.then_some(SESSION_PANEL))
    }

    /// The terminal bound to session `id` of its bound process (the same
    /// token derivation as a probe's binding), with the check kept.
    /// `unheld`: the proof of a session the process does not hold (the
    /// binding's reason, kept over a restart); `None`: one it holds.
    pub(super) fn bind_checked(&self, t: &TerminalId, def: &'static AgentDef, process: &ProcessKey, id: &str, path: Option<PathBuf>, held: BTreeSet<String>, unheld: Option<&'static str>) -> Option<(ConversationId, BindingToken)> {
        let conv = self.conversation_id(def, id, None);
        let token = BindingToken::from(self.engine.deriver().derive(IdKind::Binding, &[t.as_str(), &process.pid.to_string(), &process.start, def.kind, id]));
        let kept = {
            let mut inner = self.inner.lock().unwrap();
            let b = inner.bindings.get(t)?;
            if b.process.as_ref() != Some(process) {
                return None;
            }
            if b.conversation.as_ref() != Some(&conv) {
                for c in inner.convs.values_mut() {
                    if c.terminal.as_ref() == Some(t) {
                        c.terminal = None;
                        c.binding = None;
                    }
                }
                let entry = inner.convs.entry(conv.clone()).or_insert(Conv {
                    agent: def,
                    session_id: id.to_owned(),
                    path: None,
                    parent: None,
                    terminal: None,
                    binding: None,
                    reader: None,
                    turn_runs: false,
                    signed_out: false,
                });
                if path.is_some() {
                    entry.path = path;
                }
                entry.terminal = Some(t.clone());
                entry.binding = Some(token.clone());
            }
            let b = inner.bindings.get_mut(t)?;
            if let Some(proof) = unheld { b.reason = proof; }
            b.conversation = Some(conv.clone());
            b.token = Some(token.clone());
            b.moved = None;
            b.revision += 1;
            b.observed_at = crate::time::now_rfc3339();
            inner.checked.insert(t.clone(), Checked { process: process.clone(), session: id.to_owned(), held, read_at: Some(Instant::now()) });
            // Kept over a restart only when the process does not hold it.
            match unheld.map(|proof| Unheld { terminal_id: t.clone(), agent: def.kind.into(), pid: process.pid, start: process.start.clone(), session_id: id.to_owned(), proof: proof.into() }) {
                Some(p) => inner.unheld.insert(t.clone(), p.clone()).as_ref() != Some(&p),
                None => inner.unheld.remove(t).is_some(),
            }
        };
        if kept {
            self.save_unheld();
        }
        self.engine.republish();
        Some((conv, token))
    }

    /// After a restart of the source: the terminal's kept unheld binding
    /// again, with its proof, when the probe found the same process of the
    /// same agent and the session's record exists; otherwise it is dropped.
    pub(super) fn restore_unheld(&self, t: &TerminalId, def: &'static AgentDef, process: &ProcessKey) {
        let Some(p) = self.inner.lock().unwrap().unheld.get(t).cloned() else { return };
        let same = p.agent == def.kind && p.pid == process.pid && p.start == process.start;
        let proof = UNHELD_PROOFS.into_iter().find(|x| *x == p.proof);
        let path = self.cfg.env.as_ref().filter(|_| same).and_then(|env| (def.locate)(&p.session_id, env));
        if path.is_some() && proof.is_some() && self.bind_checked(t, def, process, &p.session_id, path, BTreeSet::new(), proof).is_some() {
            info!(terminal = %t, agent = def.kind, proof = p.proof, "a kept binding of a session the process does not hold is bound again");
            return;
        }
        info!(terminal = %t, agent = def.kind, same, "a kept unheld binding is dropped: another process, or no record of its session");
        self.inner.lock().unwrap().unheld.remove(t);
        self.save_unheld();
    }

    /// Writes the kept unheld bindings (atomically; a failed write is
    /// logged, they stay in memory).
    fn save_unheld(&self) {
        let Some(file) = self.cfg.unheld_file.as_ref() else { return };
        let mut list: Vec<Unheld> = self.inner.lock().unwrap().unheld.values().cloned().collect();
        list.sort_by(|a, b| a.terminal_id.as_str().cmp(b.terminal_id.as_str()));
        if let Err(e) = crate::store::write_atomic(file, &serde_json::to_vec(&list).unwrap_or_default()) {
            warn!(error = %e, "the unheld bindings were not written");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use yahui_agents::binding::{OtherThread, SessionRef};

    const LAUNCH: &str = "00000000-0000-4000-8000-000000000001";
    const NEW: &str = "00000000-0000-4000-8000-000000000004";
    const LOCK: &str = "00000000-0000-4000-8000-000000000005";

    fn key() -> ProcessKey {
        ProcessKey { pid: 4242, start: "Mon Dec 7 09:35:50 2026".into() }
    }

    /// The process holds `session` (the newest) and `others` (id, top level).
    fn holds(session: &str, others: &[(&str, bool)]) -> Resolution {
        Resolution::Bound {
            process: key(),
            session: SessionRef { agent: "codex", session_id: session.into(), path: None },
            proof: "open_rollout",
            others: others.iter().map(|(s, t)| OtherThread { session_id: (*s).into(), top_level: *t }).collect(),
        }
    }

    fn checked(session: &str, res: &Resolution) -> Checked {
        Checked { process: key(), session: session.into(), held: held(res), read_at: Some(Instant::now()) }
    }

    /// Launched on the original, `/new` (a newer thread), `/resume` of the
    /// original: the process holds both, the newer one sorts last, so by
    /// the threads alone it moved to the new one. The panel named the
    /// original: checked, it has not moved, while the same two are held.
    #[test]
    fn a_resumed_session_named_by_its_panel_stays_bound() {
        let now = Instant::now();
        let res = holds(NEW, &[(LAUNCH, true)]);
        assert_eq!(res.moved_from(LAUNCH), Moved::To(NEW.into()));
        let c = checked(LAUNCH, &res);
        assert_eq!(moved_unless_checked(&res, LAUNCH, Some(&c), now), Moved::No);
        // Bound to the new one instead (the panel named it): not moved either.
        let c = checked(NEW, &res);
        assert_eq!(moved_unless_checked(&res, NEW, Some(&c), now), Moved::No);
        // Another session added since (a `/new` lock): the check is over.
        let more = holds(NEW, &[(LAUNCH, true), (LOCK, false)]);
        assert_eq!(moved_unless_checked(&more, NEW, Some(&c), now), Moved::Unclear(LAUNCH.into()));
        assert!(check_over(&more, NEW, Some(&c)) && !check_over(&res, NEW, Some(&c)));
        // Another process: over.
        let other = Checked { process: ProcessKey { pid: 1, start: "x".into() }, ..checked(LAUNCH, &res) };
        assert_eq!(moved_unless_checked(&res, LAUNCH, Some(&other), now), Moved::To(NEW.into()));
        assert!(check_over(&res, LAUNCH, Some(&other)));
        // A check of another session than the bound one says nothing.
        assert_eq!(moved_unless_checked(&res, LAUNCH, Some(&checked(NEW, &res)), now), Moved::To(NEW.into()));
    }

    /// A check is evidence only while the screen reads come without a gap:
    /// with the same sessions held, reads stopped for longer than
    /// [`CHECK_READ_GAP`] (a `/resume` picker could have come and gone
    /// unseen) leave the session unclear, and a read after the gap
    /// does not bring the check back. Reads that keep coming keep it. A
    /// picker read ends it at once. Before, the check stood until a picker
    /// was read, however long nobody looked.
    #[test]
    fn a_check_stands_only_while_the_screen_reads_come_without_a_gap() {
        let res = holds(NEW, &[(LAUNCH, true)]);
        let made = Instant::now();
        let gap = CHECK_READ_GAP + Duration::from_secs(1);
        // Reads stopped: unclear (another held session, not the checked one), whatever the held set says.
        let c = checked(LAUNCH, &res);
        assert_eq!(moved_unless_checked(&res, LAUNCH, Some(&c), made + gap), Moved::Unclear(NEW.into()));
        assert!(!c.stands(made + gap));
        // Reads every 2 s for a while (a long turn included): it stands.
        let mut c = checked(LAUNCH, &res);
        for i in 1..=10 {
            assert!(!c.read(made + Duration::from_secs(2 * i), false, true));
        }
        assert_eq!(moved_unless_checked(&res, LAUNCH, Some(&c), made + Duration::from_secs(21)), Moved::No);
        // A failed read refreshes nothing.
        assert!(!c.read(made + Duration::from_secs(22), false, false));
        assert!(!c.stands(made + Duration::from_secs(20) + gap));
        // A read after a gap ends it; later reads do not bring it back.
        let mut c = checked(LAUNCH, &res);
        assert!(c.read(made + gap, false, true));
        assert!(!c.read(made + gap + Duration::from_secs(1), false, true));
        assert_eq!(moved_unless_checked(&res, LAUNCH, Some(&c), made + gap + Duration::from_secs(1)), Moved::Unclear(NEW.into()));
        // A picker read: ended at once.
        let mut c = checked(LAUNCH, &res);
        assert!(c.read(made + Duration::from_secs(1), true, true));
        assert_eq!(moved_unless_checked(&res, LAUNCH, Some(&c), made + Duration::from_secs(1)), Moved::Unclear(NEW.into()));
        // A binding to a session the process does not hold tells no held
        // sessions apart: no gap ends it (only a picker does).
        let unheld = Checked { process: key(), session: LAUNCH.into(), held: BTreeSet::new(), read_at: Some(made) };
        assert!(unheld.stands(made + gap) && !unheld.tells_apart());
    }

    /// Only an exact, held, top-level session with a record is bound.
    #[test]
    fn only_a_held_session_with_a_record_is_bound() {
        let res = holds(NEW, &[(LAUNCH, true), (LOCK, false)]);
        let all = |_: &str| true;
        assert!(matches_held(&res, &key(), NEW, all));
        assert!(matches_held(&res, &key(), LAUNCH, all));
        // A writer lock without a record, an id it does not hold, a prefix.
        assert!(!matches_held(&res, &key(), LOCK, all));
        assert!(!matches_held(&res, &key(), "00000000-0000-4000-8000-000000000009", all));
        assert!(!matches_held(&res, &key(), &LAUNCH[..30], all));
        // No record found for it.
        assert!(!matches_held(&res, &key(), LAUNCH, |_| false));
        // Another process.
        assert!(!matches_held(&res, &ProcessKey { pid: 1, start: "x".into() }, NEW, all));
        assert!(!matches_held(&Resolution::Unavailable("identity_ambiguous"), &key(), NEW, all));
    }
}
