//! The agent service's session check (`agent.verify_session`,
//! docs/03-agents/03.03-message-representation.md §9): the agent's own
//! command that names the session typed input reaches (Codex `/status`),
//! read on the panel it opens, and the terminal bound to that session when
//! it is exactly one the bound process holds with a record.
//!
//! # When the check stands
//!
//! A check is kept per terminal ([`Checked`]): the process, the session it
//! named and every main session the process held then. While a proof shows
//! the same process holding the same sessions, the checked one is the
//! session typed input reaches ([`moved_unless_checked`]): neither the
//! binder nor the admission's fresh proof calls it moved. A proof holding
//! other sessions ends it, and so does a menu or picker read in the
//! terminal outside Yahui's own write (`observe`: `/resume`'s picker is
//! how a person switches between sessions the process already holds).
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

/// A session the user checked on the agent's own panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Checked {
    pub process: ProcessKey,
    pub session: String,
    /// Every main session the process held when it was checked.
    pub held: BTreeSet<String>,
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
/// sessions as then: it has not moved.
pub(super) fn moved_unless_checked(res: &Resolution, bound: &str, checked: Option<&Checked>) -> Moved {
    if let (Resolution::Bound { process, .. }, Some(c)) = (res, checked) {
        if c.process == *process && c.session == bound && c.held == held(res) {
            return Moved::No;
        }
    }
    res.moved_from(bound)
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
        let (rt, native) = self.engine.locate(IdKind::Terminal, terminal.as_str())
            .ok_or_else(|| unavailable(UnavailableReason::NotBound, "the terminal is gone"))?;
        if p.target.runtime_id.as_ref().is_some_and(|r| *r != rt.runtime_id)
            || p.preconditions.runtime_epoch.as_ref() != Some(&rt.epoch) {
            return Err(unavailable(UnavailableReason::BindingChanged, "the runtime changed"));
        }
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

    /// Panel-only bindings must be checked at durable dispatch, before every input.
    pub async fn check_panel_before_input(&self, adm: &Admitted) -> Result<(), ApiError> {
        let needs = self.inner.lock().unwrap().bindings.get(&adm.terminal).is_some_and(|b| b.reason == "session_panel");
        if !needs || adm.verify { return Ok(()); }
        let (check, reader) = adm.def.session_check.zip(adm.reader)
            .ok_or_else(|| unavailable(UnavailableReason::NotSupported, "no session panel"))?;
        self.check_panel_process(adm).await?;
        let (state, _) = self.read_screen(&adm.terminal, &adm.session, &adm.native, reader).await?;
        refuse_unless_empty(&state)?;
        let result = {
            let _quiet = Quiet::mark(self, &adm.terminal);
            self.walk_panel(adm, check, reader).await?
        };
        self.check_panel_process(adm).await?;
        let want = self.inner.lock().unwrap().convs.get(&adm.conversation).map(|c| c.session_id.clone());
        match result {
            Ok(id) if want.as_ref() == Some(&id) => Ok(()),
            result => {
                let mut inner = self.inner.lock().unwrap();
                inner.checked.remove(&adm.terminal);
                if let Some(b) = inner.bindings.get_mut(&adm.terminal) {
                    b.moved = Some(match result { Ok(id) => Moved::To(id), Err(_) => Moved::Unclear(want.unwrap_or_default()) });
                }
                drop(inner);
                self.engine.republish();
                Err(unavailable(UnavailableReason::SessionMoved, "the session could not be confirmed; check the session before sending"))
            }
        }
    }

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
            || self.inner.lock().unwrap().bindings.get(&adm.terminal).is_some_and(|b| b.reason == "session_panel");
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
    /// bound process holding it ([`matches_held`]), and keeps the check:
    /// the conversation and token it is bound to now.
    async fn bind_named(&self, adm: &Admitted, id: &str) -> Option<(ConversationId, BindingToken)> {
        let (rt, native) = self.engine.locate(IdKind::Terminal, adm.terminal.as_str())?;
        let t = self.engine.terminal(adm.terminal.as_str())?;
        let process = adm.process.clone()?;
        let res = self.prove(&rt, &native, adm.def.0, &t).await?;
        let env = self.cfg.env.clone()?;
        let (def, want) = (adm.def.0, id.to_owned());
        let path = tokio::task::spawn_blocking(move || (def.locate)(&want, &env)).await.ok().flatten();
        let panel_only = matches!(&res, Resolution::NotStarted { process: p } if *p == process) && path.is_some();
        if !panel_only && !matches_held(&res, &process, id, |_| path.is_some()) {
            return None;
        }
        self.bind_checked(&adm.terminal, def, &process, id, path, held(&res), panel_only)
    }

    /// The terminal bound to session `id` of its bound process (the same
    /// token derivation as a probe's binding), with the check kept.
    pub(super) fn bind_checked(&self, t: &TerminalId, def: &'static AgentDef, process: &ProcessKey, id: &str, path: Option<PathBuf>, held: BTreeSet<String>, panel_only: bool) -> Option<(ConversationId, BindingToken)> {
        let conv = self.conversation_id(def, id, None);
        let token = BindingToken::from(self.engine.deriver().derive(IdKind::Binding, &[t.as_str(), &process.pid.to_string(), &process.start, def.kind, id]));
        {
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
            if panel_only { b.reason = "session_panel"; }
            b.conversation = Some(conv.clone());
            b.token = Some(token.clone());
            b.moved = None;
            b.revision += 1;
            b.observed_at = crate::time::now_rfc3339();
            inner.checked.insert(t.clone(), Checked { process: process.clone(), session: id.to_owned(), held });
        }
        self.engine.republish();
        Some((conv, token))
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
        Checked { process: key(), session: session.into(), held: held(res) }
    }

    /// Launched on the original, `/new` (a newer thread), `/resume` of the
    /// original: the process holds both, the newer one sorts last, so by
    /// the threads alone it moved to the new one. The panel named the
    /// original: checked, it has not moved, while the same two are held.
    #[test]
    fn a_resumed_session_named_by_its_panel_stays_bound() {
        let res = holds(NEW, &[(LAUNCH, true)]);
        assert_eq!(res.moved_from(LAUNCH), Moved::To(NEW.into()));
        let c = checked(LAUNCH, &res);
        assert_eq!(moved_unless_checked(&res, LAUNCH, Some(&c)), Moved::No);
        // Bound to the new one instead (the panel named it): not moved either.
        let c = checked(NEW, &res);
        assert_eq!(moved_unless_checked(&res, NEW, Some(&c)), Moved::No);
        // Another session added since (a `/new` lock): the check is over.
        let more = holds(NEW, &[(LAUNCH, true), (LOCK, false)]);
        assert_eq!(moved_unless_checked(&more, NEW, Some(&c)), Moved::Unclear(LAUNCH.into()));
        // Another process: over.
        let other = Checked { process: ProcessKey { pid: 1, start: "x".into() }, ..checked(LAUNCH, &res) };
        assert_eq!(moved_unless_checked(&res, LAUNCH, Some(&other)), Moved::To(NEW.into()));
        // A check of another session than the bound one says nothing.
        assert_eq!(moved_unless_checked(&res, LAUNCH, Some(&checked(NEW, &res))), Moved::To(NEW.into()));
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
