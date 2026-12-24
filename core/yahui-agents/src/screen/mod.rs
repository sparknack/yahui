//! Reading an agent's terminal screen: what the TUI shows now around its
//! input box (docs/03-agents/03.03-message-representation.md §6, §9).
//!
//! The source reads the visible screen on demand (before typing a prompt,
//! before and while answering a request, and when the agent's status or
//! record suggests a dialog) and classifies it with the bound agent's
//! reader ([`crate::agents::AgentDef::screen`]):
//!
//! - [`ScreenState::Input`]: the input box is visible with nothing over it;
//!   it is empty, holds a draft, or (text-only reads of agents with a
//!   placeholder) cannot be told apart;
//! - [`ScreenState::Menu`]: a slash menu, a picker or another view the user
//!   opened in the TUI;
//! - [`ScreenState::Dialog`]: the agent asks (permission, question, plan
//!   approval, mode exit, other) with its options as shown;
//! - [`ScreenState::Unknown`]: anything else. A screen is never guessed.
//!
//! Every reader reads the whole live screen, never a window of rows at its
//! bottom: what an agent draws under its box or dialog (status rows,
//! notices, panels, lists of background work) has no fixed height. Each
//! thing is found by its own structure (the input box by its shape, a
//! dialog by its key hint row with its options and title above it), the
//! lowest match on the screen. The live part of the screen starts at the
//! input box when one is drawn ([`Screen::lowest_from`]): a dialog or
//! picker replaces the box or is drawn under it, so a key hint row above
//! the box is the transcript's (quoted text, an old dialog's rows) and
//! never read as one. Readers are tolerant (extra rows, wrapping, unknown
//! footers) and note the agent version they were written against.
//!
//! Screens come from the backend's read of the live screen: Herdr's
//! `pane.read` (`visible`, or `recent` with the viewport's row count while
//! the user has scrolled the pane back; ANSI, so faint placeholder text can
//! be told from a draft) or herdr-core's `terminal.read` (text only).

pub mod agy;
pub mod ask;
pub mod claude;
pub mod codex;
pub mod composer;
pub mod opencode;
pub mod pages;
pub mod pi;
pub mod setting;
pub mod shape;

pub use pages::{FormWalk, Pages, ReviewRow};

use serde::Serialize;
use std::fmt::Write as _;
pub use yahui_protocol::agent::SettingCategory;

/// One visible row: its text (right-trimmed) and, when the read carried
/// styles, whether each character was drawn faint (SGR 2) or dimmed gray,
/// whether it was drawn in reverse video (SGR 7: a TUI's own cursor cell),
/// and its foreground and background colours ([`Color`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Row {
    pub text: String,
    /// One entry per `char` of `text`; empty when the read had no styles.
    faint: Vec<bool>,
    /// As `faint`, and on to the last reverse-video cell when that is in
    /// the blanks trimmed after the text (a TUI's cursor after the last
    /// character of a row, or on an empty row).
    reverse: Vec<bool>,
    fg: Vec<Color>,
    bg: Vec<Color>,
}

/// A colour as the read gave it: [`DEFAULT`] (none set), a 24-bit RGB value,
/// a 256-colour index (`INDEXED | n`) or a basic SGR colour code
/// (`BASIC | code`: 30–37 / 90–97 foregrounds, 40–47 / 100–107
/// backgrounds).
pub type Color = u32;
pub const DEFAULT: Color = u32::MAX;
pub const INDEXED: Color = 0x0100_0000;
pub const BASIC: Color = 0x0200_0000;

impl Row {
    pub fn new(text: &str) -> Row {
        Row { text: text.trim_end().to_owned(), faint: Vec::new(), reverse: Vec::new(), fg: Vec::new(), bg: Vec::new() }
    }

    /// The foreground colour of char index `i` (`None`: no styles read).
    pub fn fg(&self, i: usize) -> Option<Color> {
        self.fg.get(i).copied()
    }

    /// The background colour of char index `i` (`None`: no styles read).
    pub fn bg(&self, i: usize) -> Option<Color> {
        self.bg.get(i).copied()
    }

    /// Whether the read carried styles for this row.
    pub fn styled(&self) -> bool {
        !self.fg.is_empty()
    }

    pub fn is_blank(&self) -> bool {
        self.text.trim().is_empty()
    }

    /// Whether char index `i` is drawn faint (false when no styles were
    /// read).
    pub fn faint_at(&self, i: usize) -> bool {
        self.faint.get(i).copied().unwrap_or(false)
    }

    /// Whether char index `i` is drawn in reverse video (false when no
    /// styles were read).
    pub fn reverse_at(&self, i: usize) -> bool {
        self.reverse.get(i).copied().unwrap_or(false)
    }

    /// Whether any cell of the row is drawn in reverse video, the blanks
    /// after its text included (false when no styles were read).
    pub fn has_reverse(&self) -> bool {
        self.reverse.contains(&true)
    }

    /// Whether every character from char index `from` on that is not white
    /// space is faint (true when there are none). `None`: no styles were
    /// read.
    pub fn faint_from(&self, from: usize) -> Option<bool> {
        if self.faint.is_empty() {
            return None;
        }
        for (i, c) in self.text.chars().enumerate().skip(from) {
            if !c.is_whitespace() && !self.faint.get(i).copied().unwrap_or(false) {
                return Some(false);
            }
        }
        Some(true)
    }
}

/// The visible screen, top row first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Screen {
    pub rows: Vec<Row>,
    /// The read carried styles (faint text can be told from normal text).
    pub styled: bool,
}

impl Screen {
    /// A text-only read.
    pub fn from_text(s: &str) -> Screen {
        Screen { rows: s.split('\n').map(|l| Row::new(l.trim_end_matches('\r'))).collect(), styled: false }
    }

    /// An ANSI read (SGR styles kept as "faint", reverse video and colours;
    /// every other escape sequence is skipped).
    pub fn from_ansi(s: &str) -> Screen {
        let mut rows = Vec::new();
        let mut text = String::new();
        let (mut faint, mut reverse) = (Vec::new(), Vec::new());
        let (mut fg, mut bg) = (Vec::new(), Vec::new());
        let mut st = Sgr::default();
        let mut it = s.chars().peekable();
        while let Some(c) = it.next() {
            match c {
                '\x1b' => match it.peek() {
                    Some('[') => {
                        it.next();
                        let mut params = String::new();
                        let mut fin = None;
                        for d in it.by_ref() {
                            if ('\x40'..='\x7e').contains(&d) {
                                fin = Some(d);
                                break;
                            }
                            params.push(d);
                        }
                        if fin == Some('m') {
                            st.apply(&params);
                        }
                    }
                    Some(']') | Some('P') | Some('_') | Some('^') => {
                        // OSC / DCS / APC / PM: up to BEL or ST.
                        it.next();
                        while let Some(d) = it.next() {
                            if d == '\x07' {
                                break;
                            }
                            if d == '\x1b' && it.peek() == Some(&'\\') {
                                it.next();
                                break;
                            }
                        }
                    }
                    Some(_) => {
                        it.next();
                    }
                    None => {}
                },
                '\n' => {
                    rows.push(finish_row(std::mem::take(&mut text), std::mem::take(&mut faint), std::mem::take(&mut reverse), std::mem::take(&mut fg), std::mem::take(&mut bg)));
                }
                '\r' => {}
                c if c.is_control() => {}
                c => {
                    text.push(c);
                    faint.push(st.faint());
                    reverse.push(st.reverse);
                    fg.push(st.fg);
                    bg.push(st.bg);
                }
            }
        }
        rows.push(finish_row(text, faint, reverse, fg, bg));
        Screen { rows, styled: true }
    }

    pub fn text(&self, i: usize) -> &str {
        self.rows.get(i).map_or("", |r| r.text.as_str())
    }

    /// The index of the last row that is not blank.
    pub fn last_nonblank(&self) -> Option<usize> {
        self.rows.iter().rposition(|r| !r.is_blank())
    }

    /// The screen under row `row`: the rows down to it blank, the indices
    /// kept (what a reader must not see, such as older output above a
    /// command line just typed).
    pub fn under(&self, row: usize) -> Screen {
        let rows = self.rows.iter().enumerate().map(|(i, r)| if i <= row { Row::default() } else { r.clone() }).collect();
        Screen { rows, styled: self.styled }
    }

    /// The lowest row at or after `from` that passes `f`, searched over the
    /// whole rest of the screen. A reader passes the row under its input
    /// box's first row when it found the box (everything above the box is
    /// the transcript), else 0.
    pub fn lowest_from(&self, from: usize, f: impl Fn(usize) -> bool) -> Option<usize> {
        (from..self.rows.len()).rev().find(|&i| f(i))
    }

    /// The rows as plain text (tests, diagnostics).
    pub fn plain(&self) -> String {
        let mut s = String::new();
        for r in &self.rows {
            let _ = writeln!(s, "{}", r.text);
        }
        s
    }
}

fn finish_row(text: String, mut faint: Vec<bool>, mut reverse: Vec<bool>, mut fg: Vec<Color>, mut bg: Vec<Color>) -> Row {
    let t = text.trim_end().to_owned();
    let n = t.chars().count();
    faint.truncate(n);
    let cursor = reverse.iter().rposition(|&r| r).map_or(0, |i| i + 1);
    reverse.truncate(n.max(cursor));
    fg.truncate(n);
    bg.truncate(n);
    Row { text: t, faint, reverse, fg, bg }
}

/// The SGR state that matters here: faint, a gray foreground (some TUIs
/// draw placeholders gray instead of faint), reverse video, and the
/// colours.
#[derive(Debug, Clone, Copy)]
struct Sgr {
    faint: bool,
    gray: bool,
    reverse: bool,
    fg: Color,
    bg: Color,
}

impl Default for Sgr {
    fn default() -> Self {
        Sgr { faint: false, gray: false, reverse: false, fg: DEFAULT, bg: DEFAULT }
    }
}

/// A 24-bit colour from the SGR parameters `38;2;r;g;b` starting at `i`.
fn rgb(ps: &[u32], i: usize) -> Color {
    let c = |k: usize| ps.get(i + k).copied().unwrap_or(0).min(255);
    (c(2) << 16) | (c(3) << 8) | c(4)
}

impl Sgr {
    fn faint(&self) -> bool {
        self.faint || self.gray
    }

    fn apply(&mut self, params: &str) {
        let ps: Vec<u32> = if params.is_empty() {
            vec![0]
        } else {
            params.split([';', ':']).map(|p| p.parse().unwrap_or(0)).collect()
        };
        let mut i = 0;
        while i < ps.len() {
            match ps[i] {
                0 => *self = Sgr::default(),
                2 => self.faint = true,
                22 => self.faint = false,
                7 => self.reverse = true,
                27 => self.reverse = false,
                90 => {
                    self.gray = true;
                    self.fg = BASIC | 90;
                }
                c @ (30..=37 | 91..=97) => {
                    self.gray = false;
                    self.fg = BASIC | c;
                }
                39 => {
                    self.gray = false;
                    self.fg = DEFAULT;
                }
                c @ (40..=47 | 100..=107) => self.bg = BASIC | c,
                49 => self.bg = DEFAULT,
                38 => {
                    match ps.get(i + 1) {
                        Some(5) => {
                            let n = ps.get(i + 2).copied().unwrap_or(0);
                            // 8 = bright black; 240–247: the darker grays.
                            self.gray = n == 8 || (240..=247).contains(&n);
                            self.fg = INDEXED | n.min(255);
                            i += 2;
                        }
                        Some(2) => {
                            self.gray = false;
                            self.fg = rgb(&ps, i);
                            i += 4;
                        }
                        _ => {}
                    }
                }
                48 => match ps.get(i + 1) {
                    Some(5) => {
                        self.bg = INDEXED | ps.get(i + 2).copied().unwrap_or(0).min(255);
                        i += 2;
                    }
                    Some(2) => {
                        self.bg = rgb(&ps, i);
                        i += 4;
                    }
                    _ => {}
                },
                _ => {}
            }
            i += 1;
        }
    }
}

// ---------------------------------------------------------------------------
// Classification

/// What the screen shows, as an agent's reader classifies it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ScreenState {
    /// The input box with nothing over it.
    Input { input: InputBox },
    /// A menu or picker the user opened (slash menu, model picker, rewind
    /// view); typing would go into it. `dismiss`: the key that takes this
    /// overlay away and gives back the input box as it was, changing
    /// nothing else (agy's feedback survey: `0`, Skip), where observed.
    Menu {
        menu: MenuKind,
        #[serde(skip_serializing_if = "Option::is_none")]
        dismiss: Option<&'static str>,
    },
    /// The agent asks.
    Dialog { dialog: Dialog },
    /// The TUI shows a view without a session (opencode's home screen after
    /// `/new`): typed text would start another session.
    NoSession { view: &'static str },
    /// Nothing this reader recognises; `why` names what was missing.
    Unknown { why: &'static str },
}

impl ScreenState {
    /// One word: `input_empty`, `draft`, `input_unreadable`, `menu`,
    /// `dialog`, `unknown`.
    pub fn word(&self) -> &'static str {
        match self {
            ScreenState::Input { input: InputBox::Empty } => "input_empty",
            ScreenState::Input { input: InputBox::Draft } => "draft",
            ScreenState::Input { input: InputBox::Unreadable } => "input_unreadable",
            ScreenState::Menu { .. } => "menu",
            ScreenState::Dialog { .. } => "dialog",
            ScreenState::NoSession { .. } => "no_session",
            ScreenState::Unknown { .. } => "unknown",
        }
    }

    pub fn dialog(&self) -> Option<&Dialog> {
        match self {
            ScreenState::Dialog { dialog } => Some(dialog),
            _ => None,
        }
    }

    /// What the reader names beyond [`Self::word`]: what an unknown screen
    /// was missing, the view without a session, or for a dialog whether the
    /// box under it holds a draft (no screen text).
    pub fn why(&self) -> &'static str {
        match self {
            ScreenState::Unknown { why } => why,
            ScreenState::NoSession { view } => view,
            ScreenState::Dialog { dialog } if dialog.input_below == Some(InputBox::Draft) => "draft_below",
            _ => "",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum InputBox {
    Empty,
    /// Text the user typed and has not sent.
    Draft,
    /// Text is shown but the read has no styles to tell a draft from the
    /// agent's placeholder.
    Unreadable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MenuKind {
    /// The slash-command (or completion) menu over the input box.
    Slash,
    /// A selector (model, effort, settings; agy's feedback survey).
    Picker,
    /// A history view (rewind, session tree).
    History,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DialogKind {
    Permission,
    Question,
    PlanApproval,
    ModeExit,
    /// The agent asks to trust what it would otherwise not load or run: the
    /// folder it started in, or hooks (Codex's hook prompt). Its reader
    /// gives every option its kind ([`ShownOption::kind`]).
    Trust,
    Other,
}

/// What Esc does in a dialog, where the agent's hint row or observation
/// says so.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EscMeaning {
    /// Ends the dialog and aborts the agent's turn (Codex approvals and
    /// questions).
    AbortTurn,
    /// Leaves the dialog and goes back (Codex plan: stays in Plan mode).
    Back,
    /// Cancels the dialog; the agent continues without an answer (omp).
    Cancel,
    Unknown,
}

/// How an option is confirmed once the cursor is on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Confirm {
    /// Enter on the selected option answers.
    Enter,
    /// Enter chooses the option (a radio mark moves to it); then the cursor
    /// goes to the form's Submit row and Enter submits (omp `ask`).
    ChooseThenSubmit,
}

/// How an option is carried out by keys.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OptionAct {
    /// The cursor is moved to the option's row with the arrow keys, then the
    /// dialog's [`Confirm`] answers.
    #[default]
    Row,
    /// This key, as the dialog's key legend names it (the backend's name:
    /// `ctrl+c`), wherever the cursor is.
    Key(&'static str),
}

impl OptionAct {
    fn is_row(&self) -> bool {
        *self == OptionAct::Row
    }
}

/// One option as the dialog shows it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ShownOption {
    pub label: String,
    /// The number shown before it ("1."), if any. Never pressed: the
    /// selection is moved with the arrow keys.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub digit: Option<u32>,
    /// A shortcut shown with it ("y", "esc"), if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Choosing it asks for text (omp "Other: type your own").
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub takes_text: bool,
    /// Choosing it does not stay in the session: it exits to the shell
    /// (Claude Code's and agy's folder trust "No, exit") or leaves the
    /// session for another screen (Codex's folder trust "Back to Agent
    /// Command Center"). Never offered or pressed for a session's request.
    /// At launch the two differ ([`crate::launch`]): an exit to the shell
    /// (its kind `decline`) is the ask's `decline`; an option that leaves
    /// elsewhere is never offered.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub ends_agent: bool,
    /// The kind its reader gives it, for a dialog the reader knows fully
    /// (every [`DialogKind::Trust`] dialog). `None`: the source's words
    /// decide.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<yahui_protocol::agent::OptionKind>,
    /// How it is carried out.
    #[serde(skip_serializing_if = "OptionAct::is_row")]
    pub act: OptionAct,
    /// Chosen in the terminal only: offered as such
    /// (`RequestOption.in_terminal`), never pressed. It opens another view
    /// of the agent (Codex's "Review hooks") or changes the installed agent
    /// (Codex's "Update now").
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub in_terminal: bool,
}

impl ShownOption {
    /// The id the option is offered under, from its place `i` in
    /// [`Dialog::options`]: a row `o<i+1>` (its place on the screen); an
    /// option carried out by one key its dialog's legend names, that key
    /// (`ctrl+c`).
    pub fn id(&self, i: usize) -> String {
        match self.act {
            OptionAct::Row => format!("o{}", i + 1),
            OptionAct::Key(k) => k.to_owned(),
        }
    }
}

/// A dialog read from the screen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Dialog {
    pub kind: DialogKind,
    /// The dialog's title as shown ("Would you like to run the following
    /// command?", "Plan Review", "Ask").
    pub title: String,
    /// Who asks, where the dialog says it: a sub-agent's name (Claude Code's
    /// "· from the <name> agent" after a permission's title, which is then
    /// the title without it).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub requester: Option<String>,
    /// The question, when the dialog asks one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub question: Option<String>,
    /// Lines that say what it is about ("$ ls -la", "Reason: …"), as shown
    /// (wrapped lines joined).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub subject: Vec<String>,
    pub options: Vec<ShownOption>,
    /// The option the cursor is on (index into `options`), when readable.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selected: Option<usize>,
    /// The option a radio mark shows as chosen (forms), when shown.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chosen: Option<usize>,
    /// The form's Submit row is where the cursor is (forms).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub on_submit: bool,
    pub confirm: Confirm,
    /// The options are laid out in one row and the selection moves with
    /// ←/→ (opencode's permission prompt), not ↑/↓.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub horizontal: bool,
    pub esc: EscMeaning,
    /// "Question 1/2" and the like, as shown.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub progress: Option<String>,
    /// Why Yahui does not answer it by keys (the user answers in the
    /// terminal): one of [`ANSWER_IN_TERMINAL_REASONS`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub answer_in_terminal: Option<&'static str>,
    /// The dialog is collapsed (Codex 0.172's queued question): this key
    /// (the backend's name, read from the screen's hint) opens it. Its
    /// question and options are not on the screen; the source fills them
    /// from the record. Answering presses the key, reads the screen again
    /// and answers the opened dialog only when it is that question.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub opens_with: Option<&'static str>,
    /// A collapsed dialog only: the agent's input box under it (Codex keeps
    /// the box and keeps working while a queued question waits, so a message
    /// can still be typed unless a draft is there). Not part of the request's
    /// identity.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_below: Option<InputBox>,
    /// A Claude Code question form (one question, or several on tabs): what
    /// the screen shows of it. Such a dialog is answered with one answer per
    /// question ([`pages::FormWalk`]) or its "Chat about this", never with
    /// one of `options` (the shown page's).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pages: Option<Pages>,
    /// A question form of agy, Codex, opencode or omp that Yahui answers
    /// with every question at once ([`ask`]): what the screen shows of it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub form: Option<ask::Form>,
    /// The countdown the dialog shows, after which the agent ends it by
    /// itself (omp's `Ask (14s)`, Claude Code's "auto-continue in 5s",
    /// Codex's "auto-resolves in 59s"). Not part of the request's identity:
    /// the source turns it into one steady deadline.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ends: Option<Ends>,
}

/// A dialog's countdown ([`Dialog::ends`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Ends {
    /// Seconds left, as shown.
    pub in_secs: u32,
    /// The option (index into [`Dialog::options`]) the agent takes when it
    /// runs out, where the dialog shows which.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub with: Option<usize>,
}

/// The seconds a countdown shows: "59s", "1m 00s", "1m", "2h 3m".
pub fn countdown_secs(s: &str) -> Option<u32> {
    let mut total = 0u32;
    let mut any = false;
    for w in s.split_whitespace() {
        let (n, unit) = w.split_at(w.find(|c: char| !c.is_ascii_digit())?);
        let n: u32 = n.parse().ok()?;
        total += n * match unit {
            "h" => 3600,
            "m" => 60,
            "s" => 1,
            _ => return None,
        };
        any = true;
    }
    any.then_some(total)
}

/// Every [`Dialog::answer_in_terminal`] reason a reader or the source sets
/// (`Request.unavailable_detail` on the wire; the chat page words each one,
/// `Tests/chat/request-reasons.json` is checked against this list):
///
/// - `multiple_questions`: several questions at once that Yahui does not
///   answer together: a form that shows one question at a time (Codex's
///   question form, omp, agy), or a header of several questions in a shape
///   a reader does not know (Codex's queued questions are answered from one
///   card, one after the other: [`codex::QueueWalk`]);
/// - `multi_select`: a question that takes several choices, where the
///   agent's dialog is not walked ([`pages`] walks Claude Code's);
/// - `selection_unreadable`: the read does not show which option the
///   cursor is on (a text-only read of a colour-only selection);
/// - `unknown_dialog`: a dialog this reader does not know;
/// - `no_options`: nothing to choose, a typed answer only (Codex: a queued
///   question without options that is the only one queued);
/// - `open_key_unknown`: a collapsed question whose key Yahui does not press;
/// - `menu_open`: a menu over the input box would take the key that opens a
///   collapsed question;
/// - `question_not_in_record`: a collapsed question the conversation record
///   does not have (yet): its text and options are not known;
/// - `draft_in_input`, `input_unreadable`: set by earlier sources for a
///   collapsed question with text in the input box (no longer set).
pub const ANSWER_IN_TERMINAL_REASONS: &[&str] = &[
    "multiple_questions",
    "multi_select",
    "selection_unreadable",
    "unknown_dialog",
    "no_options",
    "open_key_unknown",
    "menu_open",
    "question_not_in_record",
    "draft_in_input",
    "input_unreadable",
];

impl Dialog {
    /// The same dialog is shown when this is equal: kind, title, question,
    /// subject and option labels, with white space collapsed (so a resize
    /// that rewraps a line does not change it), and the record's call a
    /// form read from the screen is asked for ([`ask::Form::origin`]).
    /// Selection and radio marks are not part of it. A form whose
    /// questions are the screen's ([`ask::Form::screen_alone`]: omp's) is
    /// the same dialog while it asks the same questions with the same
    /// options: which field is open (omp 19.4.9 and later draw the others
    /// as summaries, without their "Other" row), the text typed into an
    /// "Other" row and how many are answered are not part of it.
    pub fn fingerprint(&self) -> String {
        let mut s = String::new();
        let _ = write!(s, "{:?}\u{1f}{}\u{1f}", self.kind, squash(&self.title));
        if let Some(f) = self.form.as_ref().filter(|f| f.screen_alone && !f.fields.is_empty()) {
            for fl in &f.fields {
                s.push_str(&squash(&fl.question));
                for r in &fl.rows {
                    s.push('\u{1e}');
                    s.push_str(&self.options.get(*r).map(|o| squash(&o.label)).unwrap_or_default());
                }
                s.push('\u{1f}');
            }
            return s;
        }
        if let Some(q) = &self.question {
            s.push_str(&squash(q));
        }
        s.push('\u{1f}');
        for l in &self.subject {
            s.push_str(&squash(l));
            s.push('\u{1e}');
        }
        s.push('\u{1f}');
        for o in &self.options {
            s.push_str(&squash(&o.label));
            s.push('\u{1e}');
        }
        if let Some(p) = &self.progress {
            s.push_str(&squash(p));
        }
        // A form whose questions are the screen's, asked for this call.
        if let Some(o) = self.form.as_ref().and_then(|f| f.origin.as_ref()) {
            s.push('\u{1f}');
            s.push_str(o.as_str());
        }
        s
    }

    /// Whether Yahui can answer it by keys.
    pub fn answerable(&self) -> bool {
        self.answer_in_terminal.is_none()
            && (self.selected.is_some() || self.on_submit || self.opens_with.is_some())
            && !self.options.is_empty()
    }

    /// What a request read from this dialog says it is about (the launch's
    /// ask and a session's request alike): the subject (`$ ` lines give the
    /// command; `Folder: `, `Path: ` and `Destination: ` lines the paths)
    /// and the message's paragraphs, to be joined by a blank line: each
    /// `Reason: ` line, the question (a question dialog's question is not
    /// its message), then for a trust dialog its other subject lines, as
    /// shown, as one paragraph.
    pub fn request_parts(&self) -> (yahui_protocol::agent::RequestSubject, Vec<String>) {
        let mut subject = yahui_protocol::agent::RequestSubject::default();
        let mut message: Vec<String> = Vec::new();
        let mut rest: Vec<&str> = Vec::new();
        for l in &self.subject {
            if let Some(c) = l.strip_prefix("$ ") {
                subject.command = Some(c.to_owned());
            } else if let Some(p) = ["Folder: ", "Path: ", "Destination: "].iter().find_map(|k| l.strip_prefix(k)) {
                subject.paths.push(p.to_owned());
            } else if let Some(r) = l.strip_prefix("Reason: ") {
                message.push(r.to_owned());
            } else {
                rest.push(l);
            }
        }
        if let Some(q) = self.question.as_ref().filter(|_| self.kind != DialogKind::Question) {
            message.push(q.clone());
        }
        if self.kind == DialogKind::Trust && !rest.is_empty() {
            message.push(rest.join("\n"));
        }
        (subject, message)
    }
}

/// White space collapsed to single spaces.
pub fn squash(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A label and a description written as columns ("Yes, implement this
/// plan          Switch to Default …"): split at the first run of two or
/// more spaces.
pub(crate) fn split_columns(s: &str) -> (String, Option<String>) {
    let s = s.trim();
    if let Some(i) = s.find("  ") {
        let (a, b) = s.split_at(i);
        let b = b.trim();
        if !b.is_empty() {
            return (a.trim().to_owned(), Some(b.to_owned()));
        }
    }
    (s.to_owned(), None)
}

/// A trailing shortcut in parentheses ("Yes, proceed (y)" → ("Yes,
/// proceed", "y")): one to five letters.
pub(crate) fn split_key(label: &str) -> (String, Option<String>) {
    let l = label.trim_end();
    if let Some(open) = l.rfind(" (") {
        let inner = &l[open + 2..];
        if let Some(k) = inner.strip_suffix(')') {
            if (1..=5).contains(&k.chars().count()) && k.chars().all(|c| c.is_ascii_alphanumeric()) {
                return (l[..open].trim_end().to_owned(), Some(k.to_owned()));
            }
        }
    }
    (l.to_owned(), None)
}

// ---------------------------------------------------------------------------
// Numbered rows

/// One row of a numbered list as a terminal picker draws it ("❯ 2. Green"):
/// its number, its label (the rest of the row), and whether a cursor mark
/// stands before the number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NumberedRow {
    pub number: u32,
    pub label: String,
    pub cursor: bool,
}

/// The marks pickers draw before the row under their cursor.
const CURSOR_MARKS: &[char] = &['❯', '›', '>', '▶', '→', '➜'];

/// A numbered row ("  2. Green", "❯ 1. Red"): at most six columns in, an
/// optional cursor mark, a number of one or two digits, ". ", a label.
/// Returns the row and the column of its number.
fn numbered_row(t: &str) -> Option<(NumberedRow, usize)> {
    let lead = t.chars().take_while(|c| *c == ' ').count();
    if lead > 6 {
        return None;
    }
    let r = &t[lead..];
    let (cursor, r) = match r.chars().next().filter(|c| CURSOR_MARKS.contains(c)) {
        Some(c) => (true, r[c.len_utf8()..].trim_start()),
        None => (false, r),
    };
    let dot = r.find(". ")?;
    let digits = &r[..dot];
    if digits.is_empty() || digits.len() > 2 || !digits.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let label = squash(&r[dot + 2..]);
    if label.is_empty() {
        return None;
    }
    let col = t.chars().count() - r.chars().count();
    Some((NumberedRow { number: digits.parse().ok()?, label, cursor }, col))
}

/// A row between two numbered rows of one list: blank, a rule (`─`, `╌`,
/// `-`), or text deeper than the numbers (an option's description).
fn inside_list(t: &str, col: usize) -> bool {
    let tt = t.trim();
    tt.is_empty() || (tt.chars().count() >= 3 && tt.chars().all(|c| matches!(c, '─' | '╌' | '-'))) || t.chars().take_while(|c| *c == ' ').count() > col
}

/// The numbered lists on the screen, top first: rows numbered 1, 2, … in
/// order, with only blank rows, rules and deeper rows between them.
pub fn numbered_lists(s: &Screen) -> Vec<Vec<NumberedRow>> {
    let mut out: Vec<Vec<NumberedRow>> = Vec::new();
    let mut cur: Option<(Vec<NumberedRow>, usize)> = None;
    for r in &s.rows {
        let t = r.text.as_str();
        match (numbered_row(t), cur.as_mut()) {
            (Some((row, _)), Some((list, _))) if row.number as usize == list.len() + 1 => list.push(row),
            (Some((row, col)), _) => {
                out.extend(cur.take().map(|(l, _)| l));
                if row.number == 1 {
                    cur = Some((vec![row], col));
                }
            }
            (None, Some((_, col))) if inside_list(t, *col) => {}
            (None, _) => out.extend(cur.take().map(|(l, _)| l)),
        }
    }
    out.extend(cur.map(|(l, _)| l));
    out
}

/// Whether a question whose options are `labels` (as its record gives
/// them, in order) stands on a screen its agent's reader does not know as
/// a picker of numbered rows, so that the number key of an option's row
/// chooses it ([`crate::agents::AgentDef::picks_by_number`]): exactly one
/// numbered list with a cursor mark on exactly one row, whose first rows
/// are the labels in order (white space collapsed). Rows after them (the
/// agent's own: a typed answer, a way out) are allowed and never pressed.
/// Refused, with why: more than nine labels (no single key), no such list
/// (`no_numbered_rows`), several (`several_lists`), fewer rows than labels
/// (`fewer_rows`), a label that differs (`label_differs`).
pub fn numbered_pick(s: &Screen, labels: &[&str]) -> Result<(), &'static str> {
    if labels.is_empty() || labels.len() > 9 {
        return Err("not_one_key");
    }
    let lists: Vec<Vec<NumberedRow>> = numbered_lists(s).into_iter().filter(|l| l.iter().filter(|r| r.cursor).count() == 1).collect();
    let [list] = lists.as_slice() else {
        return Err(if lists.is_empty() { "no_numbered_rows" } else { "several_lists" });
    };
    if list.len() < labels.len() {
        return Err("fewer_rows");
    }
    if list.iter().zip(labels).any(|(r, l)| r.label != squash(l)) {
        return Err("label_differs");
    }
    Ok(())
}

/// The key that chooses row `n` (1–9) of a picker that takes a row's number.
pub fn number_key(n: usize) -> Option<&'static str> {
    ["1", "2", "3", "4", "5", "6", "7", "8", "9"].get(n.checked_sub(1)?).copied()
}

// ---------------------------------------------------------------------------
// Answering

/// The text of an answer as it is typed into a dialog: line endings as LF,
/// refused like a prompt's text (03.03 §9) when it is empty, over
/// `PROMPT_MAX_BYTES` or holds a control character other than LF and TAB
/// (a paste must not be able to end its bracket or press keys). A dialog
/// that takes no line break refuses it itself.
pub fn answer_text(text: &str) -> Result<String, yahui_protocol::agent::TextRefusal> {
    use yahui_protocol::agent::TextRefusal;
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    if text.trim().is_empty() {
        return Err(TextRefusal::EmptyText);
    }
    if text.len() > yahui_protocol::agent::PROMPT_MAX_BYTES {
        return Err(TextRefusal::TextTooLarge);
    }
    if text.chars().any(|c| (c.is_control() && c != '\n' && c != '\t') || c == '\u{7f}') {
        return Err(TextRefusal::ControlCharacters);
    }
    Ok(text)
}

/// One step of a walk that answers a dialog one screen at a time
/// ([`Walk`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Move {
    /// Press these keys (backend key names: `up`, `down`, `left`, `right`,
    /// `space`, `tab`, `shift+tab`, `enter`, …), read the screen and ask
    /// again.
    Keys(Vec<&'static str>),
    /// Paste this text (bracketed where the program turned bracketed paste
    /// on) where the cursor is, read the screen and ask again. The text has
    /// passed [`answer_text`].
    Type(String),
    /// Press this key: it sends the answer; the dialog should then go.
    Submit(&'static str),
    /// Press this key: it sends one answer of several and the dialog stays
    /// for the next one (Codex's queued questions, [`codex::QueueWalk`]);
    /// read the screen and ask again. A stop after it is `partly_answered`.
    Sends(&'static str),
    /// The screen still shows what it showed before the last step (not
    /// redrawn yet, or the step did nothing): read it again; after the
    /// caller's wait, give up with [`Walk::stalled`].
    Again,
    /// The screen is not what the walk expects: press nothing more.
    Stop(yahui_protocol::agent::NotSentReason, &'static str),
}

/// Answering a dialog one screen at a time: given each screen read after
/// the previous step, the next step, only when the screen shows what that
/// step should have made. A dialog whose answer takes more than moving the
/// cursor and Enter (several questions, several choices, typed text) is
/// answered by its agent's walk; Claude Code's question forms by
/// [`FormWalk`]. Another agent's walk implements this trait in its reader's
/// module; the source drives any walk the same way.
pub trait Walk: Send {
    /// The next step, given the screen as read now (after the last step).
    fn next(&mut self, s: &ScreenState) -> Move;
    /// Why the walk ends when the screen stays as it was after the last
    /// step.
    fn stalled(&self) -> (yahui_protocol::agent::NotSentReason, &'static str);
}

/// One step of answering a dialog by keys. Between steps the source reads
/// the screen again and checks that the same dialog is still shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnswerStep {
    /// Move the cursor to option `index` with the arrow keys (from where the
    /// screen says it is), then read again and check it is there.
    MoveTo(usize),
    /// Move the cursor to the form's Submit row (forms), then check.
    MoveToSubmit,
    /// Press Enter to choose the option under the cursor (forms: the radio
    /// mark moves there; the dialog stays).
    Choose,
    /// Press Enter to answer; afterwards the dialog should be gone.
    Submit,
}

/// The steps that answer `d` with option `target`.
pub fn answer_steps(d: &Dialog, target: usize) -> Vec<AnswerStep> {
    match d.confirm {
        Confirm::Enter => vec![AnswerStep::MoveTo(target), AnswerStep::Submit],
        Confirm::ChooseThenSubmit => {
            vec![AnswerStep::MoveTo(target), AnswerStep::Choose, AnswerStep::MoveToSubmit, AnswerStep::Submit]
        }
    }
}

/// The arrow keys that move the cursor from `from` to `to` (no wrapping is
/// relied on).
pub fn arrows(from: usize, to: usize) -> Vec<&'static str> {
    if to >= from {
        vec!["down"; to - from]
    } else {
        vec!["up"; from - to]
    }
}

/// The arrow keys for dialog `d`: ←/→ when its options are in one row.
pub fn arrows_for(d: &Dialog, from: usize, to: usize) -> Vec<&'static str> {
    if !d.horizontal {
        return arrows(from, to);
    }
    if to >= from {
        vec!["right"; to - from]
    } else {
        vec!["left"; from - to]
    }
}

/// The per-agent screen reader.
pub type Reader = fn(&Screen) -> ScreenState;

/// Reads the settings an agent shows on its screen (a status line): model
/// and effort as shown. Empty when none is visible, and empty rather than a
/// guess: a status line whose parts the user chooses and orders (Codex's
/// `tui.status_line`, pi's extensions) is read by what a part means, never
/// by where it stands.
pub type StatusLine = fn(&Screen, &Known) -> Vec<(SettingCategory, String)>;

/// One message the agent holds while it works, as its screen shows it:
/// `Queued` waits for the turn to end, `Steer` waits for
/// the turn's next opening (after the agent's own steer gesture).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Queued {
    /// As shown; a cut one with its cut mark.
    pub text: String,
    pub delivery: yahui_protocol::agent::Delivery,
    /// The agent shows only the start of the message: `cut` is that start
    /// without the mark (`Some`), the message's first line begins with it.
    pub cut: Option<String>,
}

/// Reads the messages an agent's screen shows as held (oldest first).
/// Empty when none is shown, or when the screen is not one this reader
/// knows.
pub type QueueReader = fn(&Screen) -> Vec<Queued>;

/// A prompt the source typed into the agent and saw submitted, that the
/// record does not show yet: what a held message the screen shows cut may
/// be.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeliveredPrompt {
    pub command_id: yahui_protocol::CommandId,
    pub text: String,
}

/// The held messages for `live.queue` (`screen:{i}` ids, oldest first). A
/// row shown whole stays as shown (a client pairs it by its text). A cut
/// one is the delivered prompt whose first line begins with the row's
/// start (white space run together) when exactly one such prompt is left
/// (one a row shown whole has, or one an earlier row took, is not): that
/// prompt's command and whole text. Otherwise it is the start as shown,
/// `text_cut`, with no command.
pub fn queue_entries(held: Vec<Queued>, delivered: &[DeliveredPrompt]) -> Vec<yahui_protocol::agent::QueueEntry> {
    use yahui_protocol::agent::{Body, QueueEntry};
    let mut used: Vec<bool> = delivered.iter().map(|d| held.iter().any(|q| q.cut.is_none() && squash(&q.text) == squash(&d.text))).collect();
    held.into_iter()
        .enumerate()
        .map(|(i, q)| {
            let id = format!("screen:{i}");
            let Some(start) = q.cut.as_deref().map(squash).filter(|s| !s.is_empty()) else {
                return QueueEntry { id, text_cut: q.cut.is_some(), text: Body::inline(q.text), delivery: Some(q.delivery), command_id: None };
            };
            let first_line = |t: &str| squash(t.lines().find(|l| !l.trim().is_empty()).unwrap_or(""));
            let mut found = (0..delivered.len()).filter(|&j| !used[j] && first_line(&delivered[j].text).starts_with(&start));
            match (found.next(), found.next()) {
                (Some(j), None) => {
                    used[j] = true;
                    let d = &delivered[j];
                    QueueEntry { id, text: Body::inline(d.text.clone()), delivery: Some(q.delivery), command_id: Some(d.command_id.clone()), text_cut: false }
                }
                _ => QueueEntry { id, text: Body::inline(q.text), delivery: Some(q.delivery), command_id: None, text_cut: true },
            }
        })
        .collect()
}

/// What the source knows that tells a status line's parts apart: the names
/// a model can be shown under (the agent's model choices, values and
/// display names, and the model its record names) and the effort values its
/// choices list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Known {
    pub models: Vec<String>,
    pub efforts: Vec<String>,
}

impl Known {
    /// A model name the agent is known to show (case as shown or not).
    pub fn is_model(&self, s: &str) -> bool {
        !s.is_empty() && self.models.iter().any(|m| m.eq_ignore_ascii_case(s))
    }

    /// An effort word: one of the agents' common levels or a listed choice.
    pub fn is_effort(&self, s: &str) -> bool {
        EFFORT_WORDS.contains(&s) || self.efforts.iter().any(|e| e == s)
    }
}

/// The effort levels the supported agents name (Codex `ReasoningEffort`,
/// pi's thinking levels, opencode's usual variants).
pub const EFFORT_WORDS: &[&str] = &["none", "minimal", "low", "medium", "high", "xhigh", "max"];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ansi_faint_and_gray() {
        let s = Screen::from_ansi("\x1b[0m› \x1b[2mAsk Codex\x1b[22m\n› \x1b[1mdraft\x1b[0m\n\x1b[38;5;8mgray\x1b[39m x\n\x1b]0;title\x07plain");
        assert_eq!(s.rows.len(), 4);
        assert_eq!(s.text(0), "› Ask Codex");
        assert_eq!(s.rows[0].faint_from(2), Some(true));
        assert_eq!(s.rows[1].faint_from(2), Some(false));
        assert_eq!(s.rows[2].faint_from(0), Some(false));
        assert_eq!(s.rows[2].faint_from(5), Some(false));
        assert_eq!(s.text(3), "plain");
        assert_eq!(Screen::from_text("a\nb").rows[0].faint_from(0), None);
    }

    #[test]
    fn ansi_reverse() {
        let s = Screen::from_ansi("❯ \x1b[7mx\x1b[27my\x1b[7mz\x1b[0mw");
        assert_eq!((0..6).map(|i| s.rows[0].reverse_at(i)).collect::<Vec<_>>(), [false, false, true, false, true, false]);
        assert!(!Screen::from_text("x").rows[0].reverse_at(0));
    }

    /// A cursor cell in the blanks after a row's text (or on an empty row)
    /// is kept, though the text is trimmed.
    #[test]
    fn ansi_reverse_after_the_text() {
        let s = Screen::from_ansi("\x1b[0m\x1b[7m \x1b[0m   \ndraft\x1b[0m\x1b[7m \x1b[0m  \nplain   \n\x1b[7mx\x1b[0m  ");
        assert_eq!((s.text(0), s.text(1)), ("", "draft"));
        assert!(s.rows[0].has_reverse() && s.rows[0].reverse_at(0));
        assert!(s.rows[1].has_reverse() && s.rows[1].reverse_at(5) && !s.rows[1].reverse_at(4));
        assert!(!s.rows[2].has_reverse());
        assert!(s.rows[3].has_reverse());
        assert!(!Screen::from_text("x").rows[0].has_reverse());
    }

    #[test]
    fn ansi_colours() {
        let s = Screen::from_ansi("\x1b[38;2;118;153;254;48;2;20;20;20m1.\x1b[0m \x1b[38;5;8mx\x1b[31;44my\x1b[39;49mz");
        let r = &s.rows[0];
        assert_eq!(r.text, "1. xyz");
        assert_eq!(r.fg(0), Some(0x7699fe));
        assert_eq!(r.bg(0), Some(0x141414));
        assert_eq!(r.fg(2), Some(DEFAULT));
        assert_eq!(r.fg(3), Some(INDEXED | 8));
        assert_eq!((r.fg(4), r.bg(4)), (Some(BASIC | 31), Some(BASIC | 44)));
        assert_eq!((r.fg(5), r.bg(5)), (Some(DEFAULT), Some(DEFAULT)));
        assert_eq!(Screen::from_text("a").rows[0].fg(0), None);
    }

    /// A question picker drawn in a way Claude Code's reader does not know
    /// (another header and hint row than any observed release): a rule, a
    /// header, the question, numbered options with descriptions under them,
    /// the agent's own typed-answer row, a hint. `rows` replaces the
    /// options block.
    fn new_look(rows: &str) -> Screen {
        let rule = "─".repeat(60);
        Screen::from_text(&format!(
            "● I'll ask you a question.\n\n  Steps:\n  1. Read the files\n  2. Ask you\n\n{rule}\n  Question · Colour\n\n  Which colour?\n{rows}\n\n  Press a number to choose, Esc to cancel\n"
        ))
    }

    const PICKER: &str = "  ❯ 1. Red\n       Warm\n    2. Green\n       Calm\n    3. Blue\n    4. Type something else";

    /// The record's options as numbered rows on a screen the reader does not
    /// know: the one list with a cursor, its first rows the labels in
    /// order; the row's number is the key. The transcript's numbered list
    /// above (no cursor) is not a candidate; the typed-answer row after the
    /// labels is allowed.
    #[test]
    fn a_question_the_reader_does_not_know_is_picked_by_its_rows_numbers() {
        let s = new_look(PICKER);
        assert!(matches!(claude::read(&s), ScreenState::Unknown { .. }), "{:?}", claude::read(&s));
        let lists = numbered_lists(&s);
        assert_eq!(lists.len(), 2, "{lists:?}");
        assert_eq!(lists[1].iter().map(|r| (r.number, r.label.as_str(), r.cursor)).collect::<Vec<_>>(), [(1, "Red", true), (2, "Green", false), (3, "Blue", false), (4, "Type something else", false)]);
        assert_eq!(numbered_pick(&s, &["Red", "Green", "Blue"]), Ok(()));
        assert_eq!((number_key(1), number_key(3), number_key(9), number_key(10), number_key(0)), (Some("1"), Some("3"), Some("9"), None, None));
        // The cursor elsewhere, another mark: the same.
        assert_eq!(numbered_pick(&new_look("    1. Red\n  › 2. Green\n    3. Blue"), &["Red", "Green", "Blue"]), Ok(()));
        // Claude Code's own picker rows as observed (its question form, 120
        // and 40 columns): the same rows; a choice made earlier ("Turbo ✔")
        // is not the label.
        let fixture = |name: &str| Screen::from_text(&std::fs::read_to_string(format!("{}/tests/fixtures/screens/claude/{name}.txt", env!("CARGO_MANIFEST_DIR"))).unwrap());
        assert_eq!(numbered_pick(&fixture("ask346-day"), &["Monday", "Friday"]), Ok(()));
        assert_eq!(numbered_pick(&fixture("ask346-mode-w40"), &["Fast", "Safe"]), Ok(()));
        assert_eq!(numbered_pick(&fixture("ask346-mode-w40"), &["Fast", "Safe", "Turbo"]), Err("label_differs"));
    }

    /// Anything but an exact match is refused before any key: fewer rows
    /// than options, a label that differs (a mark beside it, a label a
    /// narrow pane wrapped), the order changed, no cursor, two lists with a
    /// cursor, more options than single keys.
    #[test]
    fn numbered_rows_that_do_not_match_exactly_are_refused() {
        let labels = ["Red", "Green", "Blue"];
        assert_eq!(numbered_pick(&new_look("  ❯ 1. Red\n    2. Green"), &labels), Err("fewer_rows"));
        assert_eq!(numbered_pick(&new_look("  ❯ 1. Red\n    2. Green ✔\n    3. Blue"), &labels), Err("label_differs"));
        assert_eq!(numbered_pick(&new_look("  ❯ 1. Green\n    2. Red\n    3. Blue"), &labels), Err("label_differs"));
        // 40 columns: a long label wraps under itself.
        let long = ["A colour like the sea at night", "Red"];
        assert_eq!(numbered_pick(&new_look("  ❯ 1. A colour like the sea at\n       night\n    2. Red"), &long), Err("label_differs"));
        assert_eq!(numbered_pick(&new_look("    1. Red\n    2. Green\n    3. Blue"), &labels), Err("no_numbered_rows"));
        assert_eq!(numbered_pick(&new_look(&format!("{PICKER}\n\n  ❯ 1. Red\n    2. Green\n    3. Blue")), &labels), Err("several_lists"));
        let ten: Vec<String> = (1..=10).map(|n| format!("Option {n}")).collect();
        let rows: String = ten.iter().enumerate().map(|(i, l)| format!("  {} {}. {l}\n", if i == 0 { '❯' } else { ' ' }, i + 1)).collect();
        assert_eq!(numbered_pick(&new_look(&rows), &ten.iter().map(String::as_str).collect::<Vec<_>>()), Err("not_one_key"));
        assert_eq!(numbered_pick(&new_look(PICKER), &[]), Err("not_one_key"));
    }

    #[test]
    fn columns_and_keys() {
        assert_eq!(split_columns("Yes, implement this plan          Switch to Default"), ("Yes, implement this plan".into(), Some("Switch to Default".into())));
        assert_eq!(split_key("Yes, proceed (y)"), ("Yes, proceed".into(), Some("y".into())));
        assert_eq!(split_key("No, and tell Codex what to do differently (esc)").1.as_deref(), Some("esc"));
        assert_eq!(split_key("Keep context (~16k / 272k)").1, None);
        assert_eq!(arrows(2, 0), vec!["up", "up"]);
        assert_eq!(arrows(0, 1), vec!["down"]);
    }
}
