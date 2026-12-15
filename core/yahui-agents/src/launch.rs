//! Starting an agent in a terminal's shell (docs/03-agents/03.03 §2.2,
//! protocol/agent-launch.md): the command line Yahui types for each agent,
//! and what a launching terminal's screen shows until the agent's session
//! is bound.
//!
//! The source types [`LaunchDef::command_line`] into an idle shell (Herdr's
//! `agent.start` takes [`LaunchDef::args`] and types the executable itself),
//! then reads the screen with [`LaunchDef::read`] until the session is
//! bound. One read gives one [`LaunchScreen`]:
//!
//! - the shell's own lines first ([`read_shell`]): its "command not found"
//!   line after the command line, or its prompt back after it, or (the main
//!   signal, from the backend) the shell in the foreground again after the
//!   agent was there: `needs_terminal`, final;
//! - then the agent's launch reader ([`LaunchDef::screen`]): its input box
//!   (`ready`), a startup confirmation Yahui answers by keys ([`LaunchAsk`],
//!   `asking`), a screen passed with keys (Codex's update menu), its sign-in
//!   or first-run setup (`needs_terminal`, not final), or nothing it knows;
//! - a blank screen, or the command line still the last thing on it:
//!   `starting`.
//!
//! Nothing here keeps time: the source's timers turn an unknown screen into
//! `screen_unknown` and a long start into `launch_timeout`.

use crate::agents::{AgentDef, AGENTS};
use crate::screen::{self, squash, Dialog, DialogKind, InputBox, OptionAct, Screen, ScreenState};
use yahui_protocol::agent::{Body, LaunchReason, OptionId, OptionKind, Request, RequestId, RequestKind, RequestOption, RequestSubject};
use yahui_protocol::catalog::Launcher;

/// How Yahui starts one agent ([`AgentDef::launch`]): the command line typed
/// into the shell, and the reader of the agent's own startup screens.
#[derive(Debug)]
pub struct LaunchDef {
    /// The command the user types to start it. An alias or a shell function
    /// of that name counts (the shell runs whatever the name means there).
    pub executable: &'static str,
    /// What `yolo: true` adds to the command line (`Launcher.yolo_args`).
    /// Empty: the agent has no mode that skips its approvals for one launch.
    pub yolo_args: &'static [&'static str],
    /// Arguments every launch adds, only to keep away a prompt that would
    /// hold the start (Codex's update check) or take the input box after a
    /// turn (Claude Code's and agy's feedback surveys): the agent's own
    /// switch for that one thing, for this launch only. Never a change to
    /// the agent's configuration files; Yahui sets no environment variable.
    pub fixed_args: &'static [&'static str],
    /// Reads the agent's own screens while it starts.
    pub screen: fn(&Screen) -> LaunchScreen,
}

impl LaunchDef {
    /// The arguments after the executable: the fixed ones, then the YOLO ones
    /// when `yolo` (Herdr's `agent.start` `args`).
    pub fn args(&self, yolo: bool) -> Vec<&'static str> {
        let mut v = self.fixed_args.to_vec();
        if yolo {
            v.extend_from_slice(self.yolo_args);
        }
        v
    }

    /// The command line as typed into a POSIX shell (zsh, bash, fish): the
    /// executable and [`Self::args`], each quoted the way Herdr quotes them
    /// (left bare when made only of letters, digits and `@%_+=:,./-`).
    pub fn command_line(&self, yolo: bool) -> String {
        std::iter::once(self.executable).chain(self.args(yolo)).map(shell_quote).collect::<Vec<_>>().join(" ")
    }

    /// What one read of a launching terminal shows ([`LaunchScreen`]): the
    /// shell's own lines first ([`read_shell`]), then [`Self::screen`] on
    /// the rows under the command line just typed (all of them when it is
    /// not found: an agent that clears the screen).
    pub fn read(&self, s: &Screen, shell: &Shell) -> LaunchScreen {
        match read_shell(s, shell) {
            ShellSays::NotFound(line) => LaunchScreen::NeedsTerminal { reason: LaunchReason::CommandNotFound, detail: Some(line) },
            ShellSays::Exited(line) => LaunchScreen::NeedsTerminal { reason: LaunchReason::AgentExited, detail: line },
            says => {
                // The agent draws under the command line just typed: what is
                // above it (an earlier run's screens, older output) is not
                // its screen, so its readers, which search the whole screen,
                // never see it.
                let under = shell.before.and_then(|b| typed_row(s, b, &squash(shell.command))).map(|(_, end)| s.under(end));
                match (self.screen)(under.as_ref().unwrap_or(s)) {
                    LaunchScreen::Unknown { .. } if says == ShellSays::Typed || s.last_nonblank().is_none() => LaunchScreen::Starting,
                    other => other,
                }
            }
        }
    }
}

/// The agents Yahui can start (`AGENTS` with a [`LaunchDef`]), in the
/// table's order. The source probes the machine for their executables.
pub fn launchable() -> impl Iterator<Item = (&'static AgentDef, &'static LaunchDef)> {
    AGENTS.iter().filter_map(|d| d.launch.map(|l| (d, l)))
}

/// The `Runtime.launchers` entry of an agent Yahui can start.
pub fn launcher(def: &AgentDef) -> Option<Launcher> {
    let l = def.launch?;
    Some(Launcher {
        agent: def.kind.to_owned(),
        name: def.name.to_owned(),
        yolo_args: l.yolo_args.iter().map(|a| (*a).to_owned()).collect(),
        extra: Default::default(),
    })
}

/// Whether a process name (a foreground process's, as the backend gives
/// it: `zsh`, `-zsh`, `/bin/bash`) is an interactive shell: the terminal is
/// back at its shell.
pub fn is_shell(name: &str) -> bool {
    let base = name.rsplit('/').next().unwrap_or(name).trim_start_matches('-');
    matches!(base, "sh" | "bash" | "zsh" | "fish" | "dash" | "ksh" | "mksh" | "tcsh" | "csh")
}

fn shell_quote(v: &str) -> String {
    if !v.is_empty() && v.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '@' | '%' | '_' | '+' | '=' | ':' | ',' | '.' | '/' | '-')) {
        return v.to_owned();
    }
    format!("'{}'", v.replace('\'', "'\\''"))
}

// ---------------------------------------------------------------------------
// What a read shows

/// What one read of a launching terminal shows, as [`LaunchDef::read`]
/// classifies it. The source maps it onto `Terminal.launch.state`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchScreen {
    /// Nothing to act on yet: a blank screen, or the shell still showing the
    /// command line as the last thing (nothing changed since it was typed).
    /// `starting`.
    Starting,
    /// The agent is up at its input box and no session is bound: `ready`.
    /// `input` is the box as read, for `launch.send`'s typing gate
    /// (`Draft`: `draft_present`); `None`: a menu or picker the user opened
    /// in the terminal covers it (`menu_open`).
    Ready { input: Option<InputBox> },
    /// A startup confirmation Yahui answers by keys: `asking`.
    Ask(LaunchAsk),
    /// A screen the source passes by pressing `keys` once per sighting (not
    /// again until the screen changed); the launch stays `starting`.
    /// Codex's update menu: Esc.
    Pass { keys: &'static [&'static str], why: &'static str },
    /// `needs_terminal`: the agent's sign-in or first-run setup (not final:
    /// it may still become ready), or the shell said it has no such
    /// command, or its prompt is back (final, [`LaunchReason::is_final`]).
    /// `detail`: the line to quote, at most [`DETAIL_MAX`] characters.
    NeedsTerminal { reason: LaunchReason, detail: Option<String> },
    /// Nothing the readers know (or a dialog Yahui does not answer): after
    /// the source's wait, `screen_unknown` with `detail`.
    Unknown { why: &'static str, detail: Option<String> },
}

/// The longest `detail` (`Terminal.launch.detail`), in characters.
pub const DETAIL_MAX: usize = 200;

/// A startup confirmation as Yahui offers it (`Terminal.launch.ask`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchAsk {
    /// `trust` or `yolo_confirm`.
    pub kind: RequestKind,
    /// The dialog as read. Its [`Dialog::fingerprint`] names the ask (the
    /// request id is derived from the launch id and it, so it stays the same
    /// while the same dialog is shown); its `selected` is where the arrow
    /// keys start.
    pub dialog: Dialog,
    /// The dialog's title as shown (a trailing colon left off).
    pub title: String,
    /// The dialog's text under the title, paragraphs joined by a blank line.
    pub message: Option<String>,
    /// What it is about ([`Dialog::request_parts`]): the folder, a hook's
    /// command and file.
    pub subject: RequestSubject,
    /// What Yahui offers, in the dialog's order, an exit Yahui adds last.
    /// At least one grants nothing (kind `decline`, `reject_once`,
    /// `reject_always`, `skip` or `cancel`), and at most one has kind
    /// `decline`: it ends the agent and leaves the terminal at its shell.
    pub options: Vec<LaunchOption>,
}

/// One offered option of a [`LaunchAsk`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchOption {
    /// The dialog's own options as every request read from a screen names
    /// them ([`screen::ShownOption::id`]: `o1`, `o2`, … by their place on
    /// the screen; a key's name; `more`, `earlier`); `exit` for the exit
    /// Yahui adds.
    pub id: String,
    pub label: String,
    pub kind: OptionKind,
    /// The keys that carry it out.
    pub act: Act,
}

/// How an option is carried out by keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Act {
    /// The dialog's option (an index into `dialog.options`) that carries it
    /// out, by that option's [`OptionAct`] ([`LaunchAsk::form`]): a row as
    /// `request.answer` answers one ([`screen::answer_steps`]: arrows from
    /// `dialog.selected`, read again and check the cursor landed, Enter,
    /// wait for the dialog to go), a selection by the arrows alone, a key,
    /// or a scroll ([`screen::ScrollWalk`]).
    pub choose: usize,
    /// An exit Yahui adds only: after that, once the screen shows
    /// [`Then::after`], [`Then::key`] ends the agent and the shell comes
    /// back.
    pub then: Option<Then>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Then {
    pub after: After,
    /// A backend key name (`ctrl+c`, `ctrl+d`).
    pub key: &'static str,
}

/// What the screen shows before [`Then::key`] is pressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum After {
    /// The agent's input box ([`LaunchScreen::Ready`]; pi after "Do not
    /// trust": Ctrl+D ends it only from an empty box).
    InputBox,
}

impl LaunchAsk {
    /// The offered option `id`; `None`: not offered (`option_gone`).
    pub fn option(&self, id: &str) -> Option<&LaunchOption> {
        self.options.iter().find(|o| o.id == id)
    }

    /// How offered option `id` is carried out ([`Act::choose`]).
    pub fn form(&self, id: &str) -> Option<OptionAct> {
        let o = self.option(id)?;
        Some(self.dialog.options.get(o.act.choose).map_or(OptionAct::Row, |s| s.act))
    }

    /// Every key option `id` presses, from where the cursor is now, in order
    /// (the source presses them with reads between, [`Act`]): a row's arrows
    /// and Enter, a selection's arrows, a key. `None`: not offered, the
    /// cursor is not readable, or a walk carries it out (a scroll,
    /// [`screen::ScrollWalk`]).
    pub fn keys(&self, id: &str) -> Option<Vec<&'static str>> {
        let o = self.option(id)?;
        let from = self.dialog.selected?;
        let mut keys = match self.form(id)? {
            OptionAct::Row => {
                let mut k = screen::arrows_for(&self.dialog, from, o.act.choose);
                k.push("enter");
                k
            }
            OptionAct::Select => screen::arrows_for(&self.dialog, from, o.act.choose),
            OptionAct::Key(k) => vec![k],
            OptionAct::Scroll { .. } => return None,
        };
        if let Some(t) = o.act.then {
            keys.push(t.key);
        }
        Some(keys)
    }

    /// The ask as `Terminal.launch.ask`, with the id the source derived.
    pub fn request(&self, id: RequestId) -> Request {
        Request {
            id,
            kind: self.kind.clone(),
            title: Some(self.title.clone()),
            message: self.message.clone().map(Body::inline),
            tool_call: None,
            subject: (self.subject != RequestSubject::default()).then(|| self.subject.clone()),
            options: self
                .options
                .iter()
                .map(|o| RequestOption {
                    id: OptionId::from(o.id.clone()),
                    label: o.label.clone(),
                    kind: o.kind.clone(),
                    description: self.dialog.options.get(o.act.choose).filter(|_| o.id != EXIT_OPTION).and_then(|s| s.description.clone()),
                    takes_text: None,
                    scope: None,
                    rule: None,
                })
                .collect(),
            questions: Vec::new(),
            answer_by: None,
            types_text: None,
            requester: None,
            created_at: None,
            deadline: None,
            default_option: None,
            blocking: None,
            unavailable: None,
            unavailable_detail: None,
        }
    }
}

/// The id of the exit Yahui adds.
pub const EXIT_OPTION: &str = "exit";
/// The label of the exit Yahui adds.
pub const EXIT_LABEL: &str = "No, exit";

/// Whether choosing an option of this kind grants nothing.
fn grants_nothing(k: &OptionKind) -> bool {
    matches!(k, OptionKind::Decline | OptionKind::RejectOnce | OptionKind::RejectAlways | OptionKind::Skip | OptionKind::Cancel)
}

/// A startup dialog as an ask. Each shown option is offered with the kind
/// its reader gave it ([`screen::ShownOption::kind`], `other` without one),
/// except a row shown but not offered (`hidden`) and an option that leaves
/// the agent (`ends_agent`) other than its exit to the shell (kind
/// `decline`). `added` is the exit Yahui adds where the agent has none of
/// its own. `message`: the dialog's text as its launch reader words it,
/// else the dialog's own ([`Dialog::request_parts`]). A dialog whose cursor
/// is not readable, or that offers nothing that grants nothing, or more
/// than one decline, is not an ask (Yahui cannot answer it by keys).
pub(crate) fn ask(kind: RequestKind, dialog: Dialog, message: Option<String>, added: Option<Act>) -> LaunchScreen {
    let title = dialog.title.trim().trim_end_matches(':').trim_end().to_owned();
    if dialog.selected.is_none() {
        return LaunchScreen::Unknown { why: "selection_unreadable", detail: clip(&title) };
    }
    let mut options: Vec<LaunchOption> = Vec::new();
    for (i, o) in dialog.options.iter().enumerate() {
        let kind = o.kind.clone().unwrap_or(OptionKind::Other);
        if o.hidden || (o.ends_agent && kind != OptionKind::Decline) {
            continue;
        }
        options.push(LaunchOption { id: o.id(i), label: o.label.clone(), kind, act: Act { choose: i, then: None } });
    }
    if let Some(act) = added {
        options.push(LaunchOption { id: EXIT_OPTION.to_owned(), label: EXIT_LABEL.to_owned(), kind: OptionKind::Decline, act });
    }
    if !options.iter().any(|o| grants_nothing(&o.kind)) || options.iter().filter(|o| o.kind == OptionKind::Decline).count() > 1 {
        return LaunchScreen::Unknown { why: "no_way_out", detail: clip(&title) };
    }
    let (subject, parts) = dialog.request_parts();
    let message = message.or_else(|| Some(parts.join("\n\n"))).filter(|m| !m.trim().is_empty());
    LaunchScreen::Ask(LaunchAsk { kind, title, message, subject, options, dialog })
}

/// The launch reading of what an agent's ordinary screen reader saw: its
/// input box or a menu over it is `ready`; a trust dialog its reader knows
/// (Codex's hooks panel shown before the session is bound) is an ask; a
/// dialog the launch reader did not take, or nothing known, is unknown. So
/// is a view without a session the launch reader did not read: before its
/// session exists an agent's box is the launch reader's to report
/// (opencode's home), and a view without one is not ready.
pub(crate) fn from_reader(s: &Screen, state: ScreenState) -> LaunchScreen {
    match state {
        ScreenState::Input { input } => LaunchScreen::Ready { input: Some(input) },
        ScreenState::Menu { .. } => LaunchScreen::Ready { input: None },
        ScreenState::NoSession { view } => LaunchScreen::Unknown { why: view, detail: prominent_line(s) },
        ScreenState::Dialog { dialog } if dialog.kind == DialogKind::Trust => match dialog.answer_in_terminal {
            None => ask(RequestKind::Trust, dialog, None, None),
            Some(why) => LaunchScreen::Unknown { why, detail: clip(&dialog.title).or_else(|| prominent_line(s)) },
        },
        ScreenState::Dialog { dialog } => LaunchScreen::Unknown { why: "unknown_dialog", detail: clip(&dialog.title).or_else(|| prominent_line(s)) },
        ScreenState::Unknown { why } => LaunchScreen::Unknown { why, detail: prominent_line(s) },
    }
}

/// Rows `from..to` as paragraphs: runs of non-blank rows, each row trimmed
/// (and box sides `│` taken off), joined by a space.
pub(crate) fn paragraphs(s: &Screen, from: usize, to: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut open = false;
    for i in from..to.min(s.rows.len()) {
        let t = unbox(s.text(i));
        if t.is_empty() {
            open = false;
            continue;
        }
        match out.last_mut() {
            Some(p) if open => {
                p.push(' ');
                p.push_str(&t);
            }
            _ => out.push(t),
        }
        open = true;
    }
    out
}

/// A row's text without box sides (`│`, `┃`) and outer white space.
pub(crate) fn unbox(t: &str) -> String {
    t.trim().trim_matches(['│', '┃']).trim().to_owned()
}

/// A line cut to [`DETAIL_MAX`] characters (an ellipsis at the cut);
/// `None` when blank.
pub fn clip(t: &str) -> Option<String> {
    let t = squash(t);
    if t.is_empty() {
        return None;
    }
    if t.chars().count() <= DETAIL_MAX {
        return Some(t);
    }
    let mut c: String = t.chars().take(DETAIL_MAX - 1).collect();
    c.push('…');
    Some(c)
}

/// The screen's most prominent line, for a screen nothing here knows: in
/// the bottom part of the screen (the last 24 rows, from below the last
/// full-width rule there when one has rows under it: a dialog's top), the
/// first row with at least three letters, without box drawing or a cursor
/// mark. A guess for the user to read, never for deciding anything.
pub fn prominent_line(s: &Screen) -> Option<String> {
    let last = s.last_nonblank()?;
    let from = last.saturating_sub(24);
    let rule = |t: &str| {
        let t = t.trim();
        t.chars().count() >= 20 && t.chars().all(|c| matches!(c, '─' | '━' | '═' | '▔' | '▀' | '-'))
    };
    let top = (from..last).rev().find(|i| rule(s.text(*i))).map_or(from, |r| r + 1);
    (top..=last).find_map(|i| {
        let t: String = s
            .text(i)
            .chars()
            .filter(|c| !matches!(c, '│' | '┃' | '╭' | '╮' | '╰' | '╯' | '─' | '━' | '╹' | '▀'))
            .collect();
        let t = t.trim().trim_start_matches(['❯', '›', '→', '>', '●', '•']).trim();
        (t.chars().filter(|c| c.is_alphabetic()).count() >= 3).then(|| clip(t)).flatten()
    })
}

// ---------------------------------------------------------------------------
// The shell

/// What the source knows about the shell a launch is typed into.
#[derive(Debug, Clone, Copy, Default)]
pub struct Shell<'a> {
    /// The command line as typed ([`LaunchDef::command_line`]).
    pub command: &'a str,
    /// The terminal's screen as read right before the command was typed: an
    /// idle shell, its prompt the last row. It tells the command line just
    /// typed from older ones on the screen. `None` (not read): the shell's
    /// lines are not read for an ending; only `returned` ends a launch.
    pub before: Option<&'a Screen>,
    /// The backend showed a program other than the shell in the terminal's
    /// foreground since the command was typed, and shows the shell there
    /// again ([`is_shell`]): the agent ended. The main signal.
    pub returned: bool,
}

/// What the shell's own lines say about a launch ([`read_shell`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShellSays {
    /// The shell said it has no such command (zsh, bash and fish word it
    /// differently), right after the command line: the line as shown.
    NotFound(String),
    /// The shell's prompt is back after the command line, or `returned`:
    /// the agent ended, or the command did not run. The last line printed
    /// between the command line and the prompt, if any.
    Exited(Option<String>),
    /// Nothing changed since the command was typed (the command line is the
    /// last thing, or the screen is as it was before): nothing drawn yet.
    Typed,
    /// None of these: the agent's screen decides.
    Nothing,
}

/// Reads the shell's own lines around the command line. The command line
/// counts only where it was typed: on the prompt row of `before`, the rows
/// above it as they were then (scrolled up or not), so an older command
/// line, "not found" line or prompt on the screen never ends a launch.
pub fn read_shell(s: &Screen, shell: &Shell) -> ShellSays {
    let cmd = squash(shell.command);
    let typed = shell.before.and_then(|b| typed_row(s, b, &cmd));
    if let Some((prompt, end)) = &typed {
        let after: Vec<usize> = (end + 1..s.rows.len()).filter(|i| !s.rows[*i].is_blank()).collect();
        if let Some(i) = after.iter().take(3).find(|i| not_found_line(s.text(**i))) {
            return ShellSays::NotFound(clip(s.text(*i)).unwrap_or_default());
        }
        if let Some(&last) = after.last() {
            if prompt_shape(prompt) && squash(left(s.text(last))) == *prompt {
                let line = after.len().checked_sub(2).and_then(|k| clip(s.text(after[k])));
                return ShellSays::Exited(line);
            }
        }
    }
    if shell.returned {
        return ShellSays::Exited(None);
    }
    let Some(last) = s.last_nonblank() else { return ShellSays::Typed };
    match (shell.before, &typed) {
        (_, Some((_, end))) if *end == last => ShellSays::Typed,
        (Some(b), _) if same_screen(s, b) => ShellSays::Typed,
        (None, _) if ends_with_command(&squash(left(s.text(last))), &cmd) => ShellSays::Typed,
        _ => ShellSays::Nothing,
    }
}

/// A shell's line saying it has no such command: zsh `zsh: command not
/// found: x`, bash `bash: x: command not found` (`-bash` as a login
/// shell), fish `fish: Unknown command: x`.
fn not_found_line(t: &str) -> bool {
    let t = t.trim();
    let Some((head, rest)) = t.split_once(": ") else { return false };
    if head.contains(' ') || !head.trim_start_matches('-').ends_with("sh") {
        return false;
    }
    rest.starts_with("command not found: ") || rest.starts_with("Unknown command: ") || rest.ends_with(": command not found")
}

/// A row's text before a right-aligned part (a run of four or more spaces:
/// zsh's right prompt).
fn left(t: &str) -> &str {
    match t.find("    ") {
        Some(i) => &t[..i],
        None => t,
    }
}

/// A prompt the screen can tell apart from an agent's own rows: at least
/// two visible characters (a lone `❯`, `>` or `$` is also an agent's input
/// row; such a shell's return is seen by the foreground process only).
fn prompt_shape(prompt: &str) -> bool {
    prompt.chars().filter(|c| !c.is_whitespace()).count() >= 2
}

/// `row` ends with the command line, which starts a word there.
fn ends_with_command(row: &str, cmd: &str) -> bool {
    !cmd.is_empty() && row.strip_suffix(cmd).is_some_and(|before| before.is_empty() || before.ends_with(' '))
}

/// The prompt row of `before` with the command line typed after it, in
/// `s` (scrolled up by any number of rows, the rows above it as in
/// `before`; a command line wrapped onto any number of rows counts): the
/// prompt (squashed) and the command line's last row.
fn typed_row(s: &Screen, before: &Screen, cmd: &str) -> Option<(String, usize)> {
    let p0 = before.last_nonblank()?;
    let prompt = squash(left(before.text(p0)));
    if prompt.is_empty() || cmd.is_empty() {
        return None;
    }
    let line = format!("{}{}", nospace(&prompt), nospace(cmd));
    for k in 0..=p0 {
        let r = p0 - k;
        if r >= s.rows.len() {
            continue;
        }
        let Some(end) = line_end(s, r, &line) else { continue };
        // Scrolled: the command rows were not on `before` in the same place
        // (else they are an older command line left on the screen).
        let unchanged = |i: usize| squash(left(s.text(i))) == squash(left(before.text(i)));
        if k > 0 && (r..=end).all(unchanged) {
            continue;
        }
        if (1..=3.min(r)).all(|d| squash(left(s.text(r - d))) == squash(left(before.text(p0 - d)))) {
            return Some((prompt, end));
        }
    }
    None
}

/// The last row of `line` (a prompt and the command line typed after it,
/// without spaces) drawn from row `r` down: on row `r` alone (a right
/// prompt after it left out), or wrapped over the rows under it. Spaces are
/// not compared: a wrap may fall on one, and a row's last ones are not read.
fn line_end(s: &Screen, r: usize, line: &str) -> Option<usize> {
    if nospace(left(s.text(r))) == line {
        return Some(r);
    }
    let mut drawn = nospace(s.text(r));
    for end in r + 1..s.rows.len() {
        if drawn.is_empty() || !line.starts_with(drawn.as_str()) {
            return None;
        }
        drawn.push_str(&nospace(s.text(end)));
        if drawn == line {
            return Some(end);
        }
    }
    None
}

fn nospace(t: &str) -> String {
    t.chars().filter(|c| !c.is_whitespace()).collect()
}

/// The same rows as `before` (right-aligned parts left out).
fn same_screen(s: &Screen, before: &Screen) -> bool {
    let n = s.last_nonblank().map_or(0, |i| i + 1);
    let m = before.last_nonblank().map_or(0, |i| i + 1);
    n == m && (0..n).all(|i| squash(left(s.text(i))) == squash(left(before.text(i))))
}

// ---------------------------------------------------------------------------
// The launch definitions

pub static CLAUDE: LaunchDef = LaunchDef {
    executable: "claude",
    yolo_args: &["--dangerously-skip-permissions"],
    // Its feedback surveys ("How is Claude doing this session?" and the
    // others it shows in place of the box) are off while
    // `CLAUDE_CODE_DISABLE_FEEDBACK_SURVEY` is set, which switches nothing
    // else. `--settings` sets it for this launch only (its `env`), never
    // saved. `feedbackSurveyRate: 0` would leave the other surveys.
    fixed_args: &["--settings", r#"{"env":{"CLAUDE_CODE_DISABLE_FEEDBACK_SURVEY":"1"}}"#],
    screen: crate::screen::claude::launch,
};

pub static CODEX: LaunchDef = LaunchDef {
    executable: "codex",
    yolo_args: &["--dangerously-bypass-approvals-and-sandbox"],
    // Its update menu holds the start (observed with 0.170).
    fixed_args: &["-c", "check_for_update_on_startup=false"],
    screen: crate::screen::codex::launch,
};

pub static PI: LaunchDef = LaunchDef {
    executable: "pi",
    // pi has no approvals to skip (1.6.1's `--approve` is about project
    // resources, not tools).
    yolo_args: &[],
    fixed_args: &[],
    screen: crate::screen::pi::launch_pi,
};

pub static OMP: LaunchDef = LaunchDef {
    executable: "omp",
    yolo_args: &["--auto-approve"],
    fixed_args: &[],
    screen: crate::screen::pi::launch_omp,
};

pub static OPENCODE: LaunchDef = LaunchDef {
    executable: "opencode",
    yolo_args: &["--auto"],
    fixed_args: &[],
    screen: crate::screen::opencode::launch,
};

pub static AGY: LaunchDef = LaunchDef {
    executable: "agy",
    yolo_args: &["--dangerously-skip-permissions"],
    // Its feedback survey ("How's the CLI experience so far?") takes the
    // input box after a turn: `showFeedbackSurvey` off for this launch only
    // (`--settings` is never saved).
    fixed_args: &["--settings", r#"{"showFeedbackSurvey":false}"#],
    screen: crate::screen::agy::launch,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_lines_as_typed() {
        let claude_settings = r#"'{"env":{"CLAUDE_CODE_DISABLE_FEEDBACK_SURVEY":"1"}}'"#;
        assert_eq!(CLAUDE.command_line(false), format!("claude --settings {claude_settings}"));
        assert_eq!(CLAUDE.command_line(true), format!("claude --settings {claude_settings} --dangerously-skip-permissions"));
        assert_eq!(CODEX.command_line(false), "codex -c check_for_update_on_startup=false");
        assert_eq!(CODEX.args(true), ["-c", "check_for_update_on_startup=false", "--dangerously-bypass-approvals-and-sandbox"]);
        assert_eq!(PI.command_line(true), "pi", "no YOLO mode: nothing added");
        assert_eq!(OMP.command_line(true), "omp --auto-approve");
        assert_eq!(OPENCODE.command_line(true), "opencode --auto");
        assert_eq!(AGY.command_line(true), r#"agy --settings '{"showFeedbackSurvey":false}' --dangerously-skip-permissions"#);
        assert_eq!(shell_quote("a b'c"), "'a b'\\''c'");
    }

    /// A launch with or without YOLO → the arguments Herdr's `agent.start`
    /// gets (and the command line typed): Claude Code and agy read settings
    /// for this launch only that switch their feedback surveys off; Claude
    /// Code's set the one environment variable that does it. Yahui passes no
    /// environment of its own. Codex, opencode, pi and omp have no survey.
    #[test]
    fn every_launch_switches_the_feedback_survey_off() {
        let settings = |l: &LaunchDef, yolo: bool| -> serde_json::Value {
            let args = l.args(yolo);
            let i = args.iter().position(|a| *a == "--settings").expect("--settings");
            assert!(l.command_line(yolo).contains(&shell_quote(args[i + 1])), "typed as one word");
            serde_json::from_str(args[i + 1]).expect("a JSON object")
        };
        for yolo in [false, true] {
            assert_eq!(settings(&CLAUDE, yolo), serde_json::json!({"env": {"CLAUDE_CODE_DISABLE_FEEDBACK_SURVEY": "1"}}), "yolo {yolo}");
            assert_eq!(settings(&AGY, yolo), serde_json::json!({"showFeedbackSurvey": false}), "yolo {yolo}");
            for l in [&CODEX, &OPENCODE, &PI, &OMP] {
                assert!(!l.args(yolo).contains(&"--settings"), "{}", l.executable);
            }
        }
    }

    #[test]
    fn every_agent_has_a_launcher() {
        let ls: Vec<Launcher> = launchable().filter_map(|(d, _)| launcher(d)).collect();
        let kinds: Vec<(&str, &str, usize)> = ls.iter().map(|l| (l.agent.as_str(), l.name.as_str(), l.yolo_args.len())).collect();
        assert_eq!(
            kinds,
            [("claude", "Claude Code", 1), ("codex", "Codex", 1), ("pi", "pi", 0), ("omp", "oh-my-pi", 1), ("opencode", "opencode", 1), ("agy", "Antigravity CLI", 1)]
        );
        let execs: Vec<&str> = launchable().map(|(_, l)| l.executable).collect();
        assert_eq!(execs, ["claude", "codex", "pi", "omp", "opencode", "agy"]);
    }

    #[test]
    fn shells_by_name() {
        for n in ["zsh", "-zsh", "/bin/bash", "fish", "-bash", "sh"] {
            assert!(is_shell(n), "{n}");
        }
        for n in ["claude", "node", "codex", "pi", "zshx"] {
            assert!(!is_shell(n), "{n}");
        }
    }

    #[test]
    fn details_are_one_bounded_line() {
        assert_eq!(clip("  a   b "), Some("a b".into()));
        assert_eq!(clip("   "), None);
        let long = "x".repeat(300);
        let c = clip(&long).unwrap();
        assert_eq!(c.chars().count(), DETAIL_MAX);
        assert!(c.ends_with('…'));
    }
}
