//! The agent service's composer reads and setting changes: `agent.commands`
//! (the bound agent's slash commands and model / effort choices) and
//! `setting.set` (the agent's own session-scoped command typed like a
//! prompt, or the command that opens its picker, walked with keys; then
//! confirmed from the record or the screen, or refused by the agent's
//! answer in the record).
//!
//! # Bounds
//!
//! `agent.commands` is read on demand (a composer opening `/` or a chip),
//! never polled: one walk of the agent's documented command and skill
//! folders (at most `MAX_FILES_PER_FOLDER` files per folder, 4 KiB read per
//! file, skills at most three folders deep, `MAX_ENTRIES` rows) and one read
//! of a model list file of at most 4 MiB. An agent with a catalog query
//! (`CatalogDef`: Claude Code, agy) is asked once per running version and
//! folder and the answer kept for [`CATALOG_TTL`] (a failed one for
//! [`CATALOG_RETRY`]); one query at a time, at most [`CATALOG_TIMEOUT`],
//! its output read up to 4 MiB. A confirmation waits at most
//! [`SETTING_WAIT`], reading the record (the watched reader) or the screen
//! every [`SETTING_EVERY`]; a picker walk at most [`PICKER_WALK`], each
//! step at most [`PICKER_STEP`].

use super::screen::{Quiet, KEY_SETTLE};
use super::*;
use std::path::Path;
use yahui_agents::commands as cmds;
use yahui_agents::screen::setting::{SettingMove, SettingWalk, Target};

/// How long a setting change waits for the agent to show it.
const SETTING_WAIT: Duration = Duration::from_secs(4);
const SETTING_EVERY: Duration = Duration::from_millis(300);
/// The pause before the screen is read after a prompt was typed.
const AFTER_TYPED: Duration = Duration::from_millis(600);
/// How long the agents' model and effort choices are reused for reading
/// status lines.
const CHOICES_TTL: Duration = Duration::from_secs(30);
/// How long an agent's catalog answer is reused (its configuration may
/// change without a new version), and a failed query is not repeated.
const CATALOG_TTL: Duration = Duration::from_secs(30 * 60);
const CATALOG_RETRY: Duration = Duration::from_secs(2 * 60);
/// How long one catalog query may take (the login shell's startup files
/// included).
const CATALOG_TIMEOUT: Duration = Duration::from_secs(20);
/// How long a picker step may show nothing new, and a whole walk may take.
const PICKER_STEP: Duration = Duration::from_secs(3);
const PICKER_WALK: Duration = Duration::from_secs(30);

/// What a conversation's record states of one setting: its value, and the
/// agent's latest refusal of a change to it (`Facts::setting_refused`).
#[derive(Debug, Clone, Default)]
pub struct Recorded {
    setting: Option<Setting>,
    refused: Option<yahui_agents::projection::SettingRefusal>,
}

/// A cached catalog: the agent, its running version, the folder it was
/// asked in.
pub(super) type CatalogKey = (&'static str, Option<String>, Option<PathBuf>);
const CATALOG_BEGIN: &str = "__yahui_catalog_begin__";
const CATALOG_END: &str = "__yahui_catalog_end__";

/// The shell script that runs a catalog query between two marker lines
/// (startup files may print anything): the input line piped in, so nothing
/// from the shell's own input reaches the agent. `None` when an argument
/// would need quoting other than plain single quotes.
fn catalog_script(c: &cmds::CatalogDef) -> Option<String> {
    let q = |a: &str| (!a.contains('\'') && !a.contains('\\')).then(|| format!("'{a}'"));
    // The executable bare, so an alias or a function of that name applies
    // (as when the user types it).
    let bare = c.executable.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_');
    let mut line = vec![bare.then(|| c.executable.to_owned())?];
    for a in c.args {
        line.push(q(a)?);
    }
    let run = match c.input {
        Some(i) => format!("printf '%s\\n' {} | {}", q(i)?, line.join(" ")),
        None => line.join(" "),
    };
    Some(format!("printf '\\n%s\\n' '{CATALOG_BEGIN}'; {run}; echo {CATALOG_END}"))
}

/// The query's own output: the lines between the markers.
fn catalog_output(out: &str) -> Option<String> {
    let (_, rest) = out.split_once(&format!("\n{CATALOG_BEGIN}\n")).or_else(|| out.strip_prefix(&format!("{CATALOG_BEGIN}\n")).map(|r| ("", r)))?;
    let (inner, _) = rest.rsplit_once(CATALOG_END)?;
    Some(inner.to_owned())
}

/// Runs a catalog query in the user's login shell (interactive, as a new
/// terminal starts it: the same startup files, so a gateway set up there
/// applies), in `cwd`, in a session of its own with nothing on its input;
/// killed with everything it started after [`CATALOG_TIMEOUT`]. What can
/// differ from the agent in the pane: variables set only in that pane's
/// shell, and flags given when it was started.
async fn run_catalog(c: &'static cmds::CatalogDef, cwd: &Path) -> Option<Vec<SettingChoices>> {
    use tokio::io::AsyncReadExt as _;
    let script = catalog_script(c)?;
    let shell = crate::launch::probe::login_shell();
    let mut cmd = tokio::process::Command::new(&shell);
    cmd.args(["-l", "-i", "-c", &script])
        .current_dir(cwd)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    // SAFETY: `setsid` is async-signal-safe and touches no memory of ours.
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let started = Instant::now();
    let mut child = match cmd.spawn() {
        Ok(ch) => ch,
        Err(e) => {
            warn!(agent = c.executable, error = %e, "the catalog query could not start");
            return None;
        }
    };
    let pid = child.id();
    let mut stdout = child.stdout.take()?;
    let stderr = child.stderr.take();
    let read = async {
        let mut out = Vec::new();
        let mut limited = (&mut stdout).take(4 << 20);
        let out_read = limited.read_to_end(&mut out);
        let err_read = async {
            if let Some(e) = stderr {
                let _ = tokio::io::copy(&mut e.take(1 << 20), &mut tokio::io::sink()).await;
            }
        };
        let _ = tokio::join!(out_read, err_read);
        let _ = child.wait().await;
        out
    };
    let done = tokio::time::timeout(CATALOG_TIMEOUT, read).await;
    if let Some(pid) = pid.and_then(|p| i32::try_from(p).ok()) {
        // SAFETY: plain syscall; a group that is gone is ESRCH, ignored.
        unsafe {
            libc::kill(-pid, libc::SIGKILL);
        }
    }
    let ms = started.elapsed().as_millis() as u64;
    let Ok(out) = done else {
        warn!(agent = c.executable, ms, "the catalog query timed out");
        return None;
    };
    let choices = catalog_output(&String::from_utf8_lossy(&out)).and_then(|o| (c.parse)(&o));
    match &choices {
        Some(cs) => info!(agent = c.executable, ms, models = cs.first().map_or(0, |m| m.options.len()), "catalog read"),
        None => warn!(agent = c.executable, ms, stdout_bytes = out.len(), "the catalog query gave no catalog"),
    }
    choices
}

impl AgentService {
    /// The home the agents' files are under.
    fn home(&self) -> Option<PathBuf> {
        self.cfg.env.as_ref().map(|e| e.home.clone())
    }

    /// The agent's model and effort choices, cached for `CHOICES_TTL` (a
    /// status line is read on every poll; the choices file changes rarely).
    fn cached_choices(&self, def: &'static AgentDef) -> Arc<Vec<SettingChoices>> {
        // The agent's catalog, the latest answered.
        let latest = self
            .catalogs
            .lock()
            .unwrap()
            .iter()
            .filter(|(k, (_, c))| k.0 == def.kind && c.is_some())
            .max_by_key(|(_, (at, _))| *at)
            .and_then(|(_, (_, c))| c.clone());
        if let Some(c) = latest {
            return c;
        }
        let (Some(cd), Some(home)) = (def.commands, self.home()) else { return Arc::new(Vec::new()) };
        if let Some((at, c)) = self.choices.lock().unwrap().get(def.kind) {
            if at.elapsed() < CHOICES_TTL {
                return c.clone();
            }
        }
        let c = Arc::new((cd.settings)(&home));
        self.choices.lock().unwrap().insert(def.kind, (Instant::now(), c.clone()));
        c
    }

    /// What tells an agent's status line parts apart: the names its models
    /// are shown under (choices' values and display names, the recorded
    /// model) and its listed efforts (yahui-agents `screen::Known`).
    pub(super) fn known_for(&self, def: &'static AgentDef, recorded_model: Option<String>) -> yahui_agents::screen::Known {
        let mut k = yahui_agents::screen::Known::default();
        for c in self.cached_choices(def).iter() {
            let into = if c.category == SettingCategory::Model {
                &mut k.models
            } else if c.category == SettingCategory::Effort {
                &mut k.efforts
            } else {
                continue;
            };
            for o in &c.options {
                into.push(o.value.clone());
                if let Some(l) = &o.label {
                    into.push(l.clone());
                }
            }
        }
        if let Some(m) = recorded_model {
            // A recorded "provider/id" is also shown as its id.
            if let Some((_, id)) = m.rsplit_once('/') {
                k.models.push(id.to_owned());
            }
            k.models.push(m);
        }
        k
    }

    /// The conversation's agent and working directory (record first, then
    /// the terminal's).
    pub(super) fn conv_place(&self, id: &ConversationId) -> Result<(&'static AgentDef, Option<PathBuf>, Option<String>, bool), ApiError> {
        let (agent, terminal, reader, child) = {
            let inner = self.inner.lock().unwrap();
            let c = inner
                .convs
                .get(id)
                .ok_or_else(|| api(ApiErrorCode::TargetStale, format!("conversation {id} is not known on this machine"), Retry::AfterResync))?;
            (c.agent, c.terminal.clone(), c.reader.clone(), c.parent.is_some())
        };
        let (mut cwd, version) = match reader {
            Some(r) => {
                let r = r.lock().unwrap();
                match &r.follower {
                    Some(f) => (f.projection().info().cwd.clone(), f.projection().facts().agent_version.clone()),
                    None => (None, None),
                }
            }
            None => (None, None),
        };
        if cwd.is_none() {
            cwd = terminal.and_then(|t| self.engine.terminal(t.as_str())).and_then(|t| t.cwd.clone());
        }
        Ok((agent, cwd.map(PathBuf::from), version, child))
    }

    /// The agent's model and effort choices for a session in `cwd`: its
    /// catalog's, where it has a catalog query and that answered (asked at
    /// most once per [`CATALOG_TTL`] per version and folder); else what its
    /// files say (`CommandsDef::settings`).
    pub(super) async fn settings_for(&self, def: &'static AgentDef, cwd: Option<&Path>, version: Option<&str>) -> Vec<SettingChoices> {
        let (Some(cd), Some(home)) = (def.commands, self.home()) else { return Vec::new() };
        if let Some(cat) = cd.catalog {
            let dir = cwd.filter(|d| d.is_dir()).map(Path::to_path_buf);
            let key: CatalogKey = (def.kind, version.map(str::to_owned), dir.clone());
            let fresh = |me: &Self| {
                me.catalogs.lock().unwrap().get(&key).and_then(|(at, c)| {
                    let ttl = if c.is_some() { CATALOG_TTL } else { CATALOG_RETRY };
                    (at.elapsed() < ttl).then(|| c.clone())
                })
            };
            let found = match fresh(self) {
                Some(c) => c,
                None => {
                    let _one = self.catalog_query.lock().await;
                    match fresh(self) {
                        Some(c) => c,
                        None => {
                            let c = run_catalog(cat, dir.as_deref().unwrap_or(&home)).await.map(Arc::new);
                            self.catalogs.lock().unwrap().insert(key, (Instant::now(), c.clone()));
                            c
                        }
                    }
                }
            };
            if let Some(c) = found {
                return c.as_ref().clone();
            }
        }
        tokio::task::spawn_blocking(move || (cd.settings)(&home)).await.unwrap_or_default()
    }

    /// `agent.commands`.
    pub async fn commands(self: &Arc<Self>, p: AgentCommandsParams) -> Result<AgentCommandsResult, ApiError> {
        let (def, cwd, version, child) = self.conv_place(&p.conversation_id)?;
        let home = self.home();
        let conv = p.conversation_id.clone();
        let settings = if child { Vec::new() } else { self.settings_for(def, cwd.as_deref(), version.as_deref()).await };
        tokio::task::spawn_blocking(move || {
            let mut out = AgentCommandsResult {
                conversation_id: conv,
                agent: def.kind.to_owned(),
                table_version: String::new(),
                running_version: version.clone(),
                commands: Vec::new(),
                settings: Vec::new(),
                notes: Vec::new(),
            };
            let (Some(cd), Some(home)) = (def.commands, home) else {
                out.notes.push(format!("Yahui has no command list for {}: type the command and send it; it is typed as written.", def.name));
                return out;
            };
            out.table_version = cd.table.version.to_owned();
            let (commands, mut notes) = cmds::list(cd, &home, cwd.as_deref(), version.as_deref());
            out.commands = commands;
            if version.is_none() {
                notes.push(format!(
                    "The running {}'s version is not known to the source (its record does not carry it); the built-in commands are {}'s.",
                    def.name, cd.table.version
                ));
            } else if version.as_deref() != Some(cd.table.version) {
                notes.push(format!("The built-in commands were taken from {} {}; this one is {}.", def.name, cd.table.version, version.unwrap_or_default()));
            }
            out.notes = notes;
            if !child {
                out.settings = settings;
                if def.switch.is_none() {
                    for s in &mut out.settings {
                        s.switch = SwitchMethod::Terminal;
                    }
                }
            }
            out
        })
        .await
        .map_err(|e| api(ApiErrorCode::ReaderUnavailable, e.to_string(), Retry::Safe))
    }

    /// The text that switches a setting: the agent's session-scoped form
    /// for a value its choices list, or the command that opens its picker.
    /// Refused (nothing typed) otherwise.
    pub(super) async fn setting_text(&self, def: &'static AgentDef, x: &SettingSet, conv: &ConversationId) -> Result<String, ApiError> {
        let (Some(sw), Some(_)) = (def.switch, def.commands) else {
            return Err(unavailable(UnavailableReason::NotSupported, "Yahui does not switch this agent's settings"));
        };
        let (_, cwd, version, _) = self.conv_place(conv)?;
        let choices = self.settings_for(def, cwd.as_deref(), version.as_deref()).await;
        let c = choices.iter().find(|c| c.category == x.category);
        match c {
            Some(c) if c.switch == SwitchMethod::Command && c.options.iter().any(|o| o.value == x.value) => {}
            Some(c) if c.switch == SwitchMethod::Command => {
                return Err(refusal(invalid_input(), "setting_value_unknown", "the value is not one of the agent's choices"));
            }
            _ => return Err(unavailable(UnavailableReason::NotSupported, "this setting is changed in the agent's own picker")),
        }
        cmds::switch_text(sw, &x.category, &x.value).ok_or_else(|| refusal(invalid_input(), "setting_value_unknown", "the value cannot be typed"))
    }

    /// What is typed for a setting ([`Self::setting_text`]): the agent's
    /// session-scoped command as a prompt is, or the command that opens
    /// its picker exactly as written (no trailing space,
    /// `prepare_picker_command`), then the submit key.
    pub(super) async fn setting_input(&self, def: &'static AgentDef, x: &SettingSet, conv: &ConversationId) -> Result<AgentInput, ApiError> {
        let Some(input_def) = def.input else {
            return Err(unavailable(UnavailableReason::NotSupported, "Yahui cannot type into this agent"));
        };
        let text = self.setting_text(def, x, conv).await?;
        let picker = def.switch.and_then(|sw| cmds::picker_walk(sw, &x.category)).is_some();
        let prepared = if picker { yahui_agents::input::prepare_picker_command(input_def, &text) } else { yahui_agents::input::prepare_prompt(input_def, &text) };
        let text = prepared.map_err(|r| refusal(invalid_input(), &r.word(), "the setting's command cannot be typed"))?;
        Ok(AgentInput::Prompt { text, submit_key: input_def.submit_key })
    }

    /// After the setting's command was typed: for an agent whose setting is
    /// applied in its own picker, the walk (`screen::setting`), then the
    /// confirmation; for a typed command, the confirmation alone.
    pub async fn apply_setting(self: &Arc<Self>, adm: &Admitted) -> SettingResult {
        let x = adm.setting.as_ref().expect("a setting");
        let Some(walk) = adm.def.switch.and_then(|sw| cmds::picker_walk(sw, &x.category)) else {
            return self.confirm_setting(adm, None).await;
        };
        // What the record says before the walk: a picker's answer renews it
        // (or is a new refusal).
        let before = self.recorded_setting(&adm.conversation, &x.category).await;
        let (_, cwd, version, _) = match self.conv_place(&adm.conversation) {
            Ok(p) => p,
            Err(_) => return SettingResult { confirmed: false, observed: None, from: None, reason: Some(SettingNotApplied::PickerUnreadable), message: None },
        };
        let choices = self.settings_for(adm.def.0, cwd.as_deref(), version.as_deref()).await;
        let options = choices.into_iter().find(|c| c.category == x.category).map(|c| c.options).unwrap_or_default();
        let index = options.iter().position(|o| o.value == x.value);
        let o = index.map(|i| options[i].clone());
        let target = Target {
            value: x.value.clone(),
            index: index.filter(|_| x.category == SettingCategory::Model),
            label: o.as_ref().and_then(|o| o.label.clone()),
            description: o.as_ref().and_then(|o| o.description.clone()),
            efforts: o.and_then(|o| o.efforts),
        };
        let mut walk = walk(&target);
        match self.walk_picker(adm, walk.as_mut()).await {
            Ok(()) => self.confirm_setting(adm, Some(before)).await,
            Err((reason, why)) => {
                info!(terminal = %adm.terminal, reason = reason.as_str(), why, "setting not applied in the agent's picker");
                let observed = self.recorded_setting(&adm.conversation, &x.category).await.setting.map(|s| s.value);
                SettingResult { confirmed: false, observed, from: Some("record".into()), reason: Some(reason), message: None }
            }
        }
    }

    /// Drives a picker walk from the screen after the picker's command was
    /// typed: a read after [`KEY_SETTLE`], the walk's step, again; a step
    /// that shows nothing new for [`PICKER_STEP`] (or a walk past
    /// [`PICKER_WALK`]) asks the walk what to do ([`SettingWalk::stalled`]).
    /// No read is recorded while it runs (the picker would show as the
    /// user's menu); the caller's read after the command records the end.
    async fn walk_picker(&self, adm: &Admitted, walk: &mut dyn SettingWalk) -> Result<(), (SettingNotApplied, &'static str)> {
        let Some(reader) = adm.def.screen else { return Err((SettingNotApplied::PickerUnreadable, "the agent's screen cannot be read")) };
        let backend: Arc<dyn crate::backend::Backend> = self.engine.backend().clone();
        let _quiet = Quiet::mark(self, &adm.terminal);
        let started = Instant::now();
        let mut moved = Instant::now();
        loop {
            tokio::time::sleep(KEY_SETTLE).await;
            let read = self.read_screen(&adm.terminal, &adm.session, &adm.native, reader).await;
            let screen = read.ok().and_then(|_| self.inner.lock().unwrap().shown.get(&adm.native).cloned());
            let late = moved.elapsed() > PICKER_STEP || started.elapsed() > PICKER_WALK;
            let Some(screen) = screen else {
                if late {
                    return Err((SettingNotApplied::PickerUnreadable, "the screen could not be read"));
                }
                continue;
            };
            let mut step = walk.next(&screen);
            if late && (step == SettingMove::Again || started.elapsed() > PICKER_WALK) {
                step = walk.stalled(&screen);
            }
            match step {
                SettingMove::Keys(keys) => {
                    debug!(terminal = %adm.terminal, keys = ?keys, "picker walk: keys");
                    for key in keys {
                        if backend.agent_input(&adm.session, &adm.native, AgentInput::Key { key }).await.is_err() {
                            return Err((SettingNotApplied::PickerUnreadable, "a key was not delivered"));
                        }
                    }
                    moved = Instant::now();
                }
                SettingMove::Type(text) => {
                    debug!(terminal = %adm.terminal, chars = text.chars().count(), "picker walk: search text");
                    if backend.agent_input(&adm.session, &adm.native, AgentInput::Text { text }).await.is_err() {
                        return Err((SettingNotApplied::PickerUnreadable, "the search text was not delivered"));
                    }
                    moved = Instant::now();
                }
                SettingMove::Again => {}
                SettingMove::Applied => return Ok(()),
                SettingMove::Stop(r, why) => return Err((r, why)),
            }
        }
    }

    /// After a setting command was typed (or a picker applied it): waits
    /// until the agent shows the new value (its record, or its status line
    /// for an agent that records the change only at the next turn). With
    /// `since` (what the record said before a picker walk), a record entry
    /// written since then also confirms it: the walk checked the row it
    /// applied, and a picker names a model by words the choices may not
    /// hold (Claude Code: `router/…[1m]` for `default`). A refusal of the
    /// setting the record did not hold before (`since`, else when the wait
    /// begins) ends the wait at once: `agent_refused` with the agent's line.
    pub async fn confirm_setting(self: &Arc<Self>, adm: &Admitted, since: Option<Recorded>) -> SettingResult {
        let x = adm.setting.as_ref().expect("a setting");
        let on_screen = adm.def.switch.is_some_and(|s| s.confirm_on_screen) && adm.def.status_line.is_some();
        let refused_before = match &since {
            Some(b) => b.refused.clone(),
            None if !on_screen => self.recorded_setting(&adm.conversation, &x.category).await.refused,
            None => None,
        };
        // A model may be shown or recorded under its display name.
        let want_label = if x.category == SettingCategory::Model {
            let (cwd, version) = self.conv_place(&adm.conversation).map(|p| (p.1, p.2)).unwrap_or((None, None));
            self.settings_for(adm.def.0, cwd.as_deref(), version.as_deref())
                .await
                .into_iter()
                .find(|c| c.category == SettingCategory::Model)
                .and_then(|c| c.options.into_iter().find(|o| o.value == x.value))
                .and_then(|o| o.label)
        } else {
            None
        };
        let deadline = Instant::now() + SETTING_WAIT;
        loop {
            tokio::time::sleep(SETTING_EVERY).await;
            let matches = |v: &Option<String>| {
                v.as_deref().is_some_and(|v| v == x.value || want_label.as_deref() == Some(v) || v.ends_with(&format!("/{}", x.value)) || x.value.ends_with(&format!("/{v}")))
            };
            let mut seen = Vec::new();
            if !on_screen {
                let now = self.recorded_setting(&adm.conversation, &x.category).await;
                if let Some(refusal) = now.refused.filter(|r| Some(r) != refused_before.as_ref()) {
                    info!(terminal = %adm.terminal, "the agent refused the setting");
                    let observed = now.setting.map(|s| s.value);
                    return SettingResult { confirmed: false, observed, from: Some("record".into()), reason: Some(SettingNotApplied::AgentRefused), message: Some(refusal.message) };
                }
                let now = now.setting;
                let renewed = since.as_ref().is_some_and(|b| now.is_some() && now.as_ref().map(|s| (&s.value, &s.observed_at)) != b.setting.as_ref().map(|s| (&s.value, &s.observed_at)));
                let r = now.map(|s| s.value);
                if matches(&r) || renewed {
                    return SettingResult { confirmed: true, observed: r, from: Some("record".into()), reason: None, message: None };
                }
                seen.push(("record", r));
            }
            if adm.def.status_line.is_some() {
                let v = self.shown_setting(adm, &x.category).await;
                if matches(&v) {
                    return SettingResult { confirmed: true, observed: v, from: Some("screen".into()), reason: None, message: None };
                }
                seen.push(("screen", v));
            }
            if Instant::now() >= deadline {
                let (from, observed) = seen.into_iter().find(|(_, v)| v.is_some()).unwrap_or(("record", None));
                return SettingResult { confirmed: false, observed, from: Some(from.into()), reason: None, message: None };
            }
        }
    }

    /// The value the agent's status line shows now (one screen read).
    async fn shown_setting(&self, adm: &Admitted, category: &SettingCategory) -> Option<String> {
        let (reader, line) = (adm.def.screen?, adm.def.status_line?);
        let (state, begun) = self.read_screen(&adm.terminal, &adm.session, &adm.native, reader).await.ok()?;
        self.observe(&adm.terminal, Some(&adm.token), state, begun, None, 0);
        let screen = self.inner.lock().unwrap().shown.get(&adm.native).cloned()?;
        // The recorded model as the reader holds it (not advanced here: an
        // advance publishes the capabilities of the send still under way).
        let recorded = self
            .reader_for(&adm.conversation)
            .ok()
            .and_then(|r| r.lock().unwrap().follower.as_ref().and_then(|f| f.projection().info().setting(&SettingCategory::Model).map(|s| s.value.clone())));
        let known = self.known_for(adm.def.0, recorded);
        line(&screen, &known).into_iter().find(|(c, _)| c == category).map(|(_, v)| v)
    }

    /// What the record states of a setting now (the conversation's reader,
    /// brought up to date; its watches get the patch).
    async fn recorded_setting(self: &Arc<Self>, id: &ConversationId, category: &SettingCategory) -> Recorded {
        let Ok(reader) = self.reader_for(id) else { return Recorded::default() };
        let this = self.clone();
        let id = id.clone();
        let category = category.clone();
        tokio::task::spawn_blocking(move || {
            let mut r = reader.lock().unwrap();
            r.last_used = Instant::now();
            for o in this.advance(&id, &mut r) {
                push_all(&mut r.watches, &o);
            }
            let Some(p) = r.follower.as_ref().map(|f| f.projection()) else { return Recorded::default() };
            Recorded { setting: p.info().setting(&category).cloned(), refused: p.facts().setting_refused.clone().filter(|x| x.category == category) }
        })
        .await
        .unwrap_or_default()
    }

    /// One screen read shortly after a prompt or command was typed (an
    /// agent with a screen reader), so what it opened in the TUI (a picker,
    /// a menu) is in the capabilities at once (`menu_open`). It ends
    /// Yahui's write ([`AgentService::end_write`]): it is the first read
    /// whose draft is the user's.
    pub async fn after_typed(&self, adm: &Admitted) {
        let Some(reader) = adm.def.screen else {
            self.end_write(&adm.terminal);
            return;
        };
        tokio::time::sleep(AFTER_TYPED).await;
        self.end_write(&adm.terminal);
        let status = self.engine.terminal(adm.terminal.as_str()).and_then(|t| t.status.map(|s| s.state));
        if let Ok((state, begun)) = self.read_screen(&adm.terminal, &adm.session, &adm.native, reader).await {
            self.observe(&adm.terminal, Some(&adm.token), state, begun, status, 0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The query runs between markers, the agent's name bare (an alias of
    /// it applies), its input piped in, every argument single-quoted.
    #[test]
    fn a_catalog_query_as_the_shell_runs_it() {
        let s = catalog_script(&cmds::CLAUDE_CATALOG).unwrap();
        assert!(s.starts_with("printf '\\n%s\\n' '__yahui_catalog_begin__'; printf '%s\\n' '{\"type\":\"control_request\""), "{s}");
        assert!(s.contains("}}' | claude '-p' '--input-format' 'stream-json'"), "{s}");
        assert!(s.contains("'--settings' '{\"disableAllHooks\":true}'"), "{s}");
        assert!(s.ends_with("; echo __yahui_catalog_end__"), "{s}");
        assert_eq!(catalog_script(&cmds::AGY_CATALOG).unwrap(), "printf '\\n%s\\n' '__yahui_catalog_begin__'; agy 'models'; echo __yahui_catalog_end__");
    }

    /// Only the query's own lines count: a startup file's output before the
    /// marker is dropped, and without the end marker there is no answer.
    #[test]
    fn a_catalog_query_output_between_the_markers() {
        let out = "motd line\tnot a model\n__yahui_catalog_begin__\nm-1\tModel One\n__yahui_catalog_end__\n";
        assert_eq!(catalog_output(out).as_deref(), Some("m-1\tModel One\n"));
        assert_eq!(catalog_output("__yahui_catalog_begin__\nm-1\tModel One\n"), None);
        let c = catalog_output(out).and_then(|o| (cmds::AGY_CATALOG.parse)(&o)).unwrap();
        assert_eq!(c[0].options.len(), 1);
    }
}
