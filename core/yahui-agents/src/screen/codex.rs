//! Codex's screen (written against Codex 0.170–0.175, the folder trust and
//! the hook prompt against 0.177.4; captures in
//! `tests/fixtures/screens/codex/`, the 0.174 ones named `v174-…`, the
//! 0.175 ones `v175-…`, the 0.177 ones `v177-…`).
//!
//! A question form whose question the record does not hold (Codex 0.177's
//! code mode asks from the model's code) gives its question from the
//! screen when it is drawn whole ([`whole_question`]); a form of more
//! questions is answered in the terminal.
//!
//! Codex 0.177 ends its newer dialogs and views with a key legend
//! ("enter confirm · esc skip", [`legend`]): a screen with one is never
//! read as the input box; one no reader here knows is a dialog answered in
//! the terminal (numbered options above the legend) or an unknown view
//! (the hooks list `/hooks` opens, one event's hooks).
//!
//! Only one dialog is live, the lowest thing drawn: [`read`] reads the
//! one whose key hint row or legend is the lowest on the live screen, and
//! a trust prompt or the hook prompt only when its legend is the screen's
//! last row. What looks like a dialog higher up is the transcript's.
//!
//! Codex draws everything inline at the bottom. The input box is found by
//! the shared finder ([`composer`]): the lowest `›` at column 0 that is not
//! the transcript's echo of a message (the echo's `›` is faint, on a tinted
//! background). Codex 0.174 draws the box between two full-width gray `─`
//! rules, the status rows and key hints right under the lower one:
//!
//! ```text
//! ────────────────────────────────
//! › Ask Codex to do anything
//! ────────────────────────────────
//!   GPT-6-Luna low · ~/work/demo
//!   ← for agents · ? for shortcuts
//! ```
//!
//! Codex 0.170–0.172 drew it without rules: the `›` row, its continuation
//! rows (indented by two), a blank row, then the bottom pane's next row,
//! indented by two too (a transcript cell after a message's gap starts at
//! column 0). Menus (slash commands, the `@` Mentions list) are drawn above
//! the box; a dialog replaces the box and ends with its key hint row
//! ("Press enter to confirm or esc to cancel", "enter select · esc back",
//! "… enter to submit answer …"), numbered options with `›` on the
//! selected one. Nothing under the box is read but the status rows.
//!
//! Codex 0.172 adds asynchronous questions
//! (`request_user_input_async`): the turn goes on while the question waits
//! in the queue panel right above the input box (above its upper rule in
//! 0.174), collapsed:
//!
//! ```text
//! • Queued follow-up inputs
//!   ? 1 question · 17s
//!     ⇧← to answer
//!
//! › Ask Codex to do anything
//! ```
//!
//! (the countdown only in the last 20 s of the first 30; the key is the
//! user's `edit_queued_message` binding). The key opens the question
//! editor in the panel's place: an optional "1 of 2", the question, the
//! model's options plus "Other" (typed text), "enter submit   ⌃] skip   ⇧→
//! main prompt"; Esc collapses it again. A collapsed question is read as a
//! question dialog without text ([`Dialog::opens_with`] names the key); the
//! source fills its text and options from the record.

use super::composer::{self, Composer, Placeholder};
use super::*;
use yahui_protocol::agent::{AnswerItem, NotSentReason, OptionKind, Question};

const HINT_APPROVAL: &str = "Press enter to confirm or esc to cancel";

/// Where the live part of the screen starts ([`Screen::lowest_from`]):
/// under the input box's first row when the box is found (a dialog's
/// selected `›` option can be taken for it: the hint row is under that
/// too), else the top. A key hint row above the box is the transcript's.
fn live_from(s: &Screen) -> usize {
    composer::find(s, &BOX).map_or(0, |c| c.first() + 1)
}

/// A key hint row a dialog ends with (`t` trimmed): the approval's, the
/// question's, the question editor's, "enter select · esc back".
fn hint(t: &str) -> bool {
    t.contains(HINT_APPROVAL)
        || t.contains("esc back")
        || (t.contains("enter select") && t.contains("esc"))
        || (t.starts_with("enter submit") && t.contains(" skip"))
        || t.contains("enter to submit")
}

/// The lowest key hint row on the live screen ([`hint_at`]).
fn hint_row(s: &Screen) -> Option<(usize, String)> {
    hint_at(s, s.lowest_from(live_from(s), |i| hint(s.text(i).trim()))?)
}

/// The key hint row a dialog ends with, at row `i`: (its first row, its
/// text). Whatever Codex draws under it (a right-aligned notice "⚠ 2
/// warnings · f2 to view", the background terminals) is not read. A
/// narrow pane wraps the question's hint ("tab to add notes | enter to
/// submit answer" / "esc to interrupt", Codex 0.170 at 62 columns): the
/// wrapped part above it and the rows right under it are read as one.
fn hint_at(s: &Screen, i: usize) -> Option<(usize, String)> {
    let t = s.text(i).trim();
    if !hint(t) {
        return None;
    }
    if !t.contains("enter to submit") {
        return Some((i, t.to_owned()));
    }
    // A part wrapped above it ends with the separator.
    let end = (i..s.rows.len()).take_while(|&r| !s.rows[r].is_blank()).last().unwrap_or(i);
    let mut top = i;
    while top > 0 && i - (top - 1) < 3 && !s.rows[top - 1].is_blank() && s.text(top - 1).trim_end().ends_with('|') {
        top -= 1;
    }
    let text = (top..=end).map(|r| s.text(r).trim()).filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" ");
    Some((top, text))
}

/// A numbered option row: `› 1. label` / `  2. label` (questions are
/// indented by two more). Returns (selected, digit, text).
fn option_row(t: &str) -> Option<(bool, u32, &str)> {
    let lead = t.len() - t.trim_start().len();
    if lead > 6 {
        return None;
    }
    let r = t.trim_start();
    let (sel, r) = match r.strip_prefix('›') {
        Some(rest) => (true, rest.trim_start()),
        None => (false, r),
    };
    let dot = r.find(". ")?;
    let n: u32 = r[..dot].parse().ok()?;
    Some((sel, n, &r[dot + 2..]))
}

/// The option block that ends right above `end` (blank rows allowed
/// between): consecutive numbered rows; continuation rows (deeper
/// indentation, no number: a wrapped label or description, Codex wraps
/// them under the option) are joined to the option above them.
fn options_above(s: &Screen, end: usize) -> Option<(usize, Vec<(bool, u32, String)>)> {
    let mut i = end;
    // Blank rows and a scroll mark ("↓") between the options and the hint.
    while i > 0 && (s.rows[i - 1].is_blank() || matches!(s.text(i - 1).trim(), "↓" | "↑")) {
        i -= 1;
    }
    let mut out = Vec::new();
    let mut first = i;
    // Continuation rows seen (bottom up) since the last option row.
    let mut cont: Vec<&str> = Vec::new();
    while i > 0 {
        let t = s.text(i - 1);
        if let Some((sel, n, rest)) = option_row(t) {
            let mut text = rest.to_owned();
            for c in cont.drain(..).rev() {
                // A word broken at its hyphen ("sweet-" / "tart") is
                // joined without a space.
                if !text.ends_with('-') {
                    text.push(' ');
                }
                text.push_str(c.trim());
            }
            out.push((sel, n, text));
            first = i - 1;
        } else if !t.trim().is_empty() && t.starts_with("     ") && cont.len() < 12 {
            cont.push(t);
        } else {
            break;
        }
        i -= 1;
    }
    if out.is_empty() {
        return None;
    }
    out.reverse();
    // Numbered 1..n in order.
    if out.iter().enumerate().any(|(k, o)| o.1 != k as u32 + 1) {
        return None;
    }
    Some((first, out))
}

/// The row a dialog, a view or a picker ends with: a key hint row
/// ([`hint`]), a key legend ([`legend`]), the trust prompt's "enter
/// continue …" ([`continues`]) or the key row of `/resume`'s picker.
fn ends(t: &str) -> bool {
    hint(t.trim()) || legend(t).is_some() || continues(t) || t.contains("enter resume")
}

/// The row the lowest dialog, view or picker on the live screen ends with
/// ([`ends`], from [`live_from`]). Only one dialog is live, and it is the
/// lowest thing Codex draws: a row higher up that looks like a dialog's
/// end is the transcript's (an agent quoting a file, a tool's output, a
/// hook's name), never read as one.
fn last_end(s: &Screen) -> Option<usize> {
    s.lowest_from(live_from(s), |i| ends(s.text(i)))
}

/// Codex's screen reader: only the dialog that ends at the bottom
/// ([`last_end`]) is read. A trust prompt or the hook prompt is drawn alone
/// under the transcript: read only when its legend is the screen's last
/// non-blank row (every capture, 28 to 120 columns). A dialog with a key
/// hint row can have notices and panels under it ([`hint_at`]).
pub fn read(s: &Screen) -> ScreenState {
    // `/status` (0.175): its row marker would read as a draft's `›`.
    if status_overlay(s).is_some() {
        return ScreenState::Menu { menu: MenuKind::Picker, dismiss: None };
    }
    let end = last_end(s);
    if let Some(h) = end {
        // The full-screen session picker of `/resume` (observed 0.170): its
        // key rows "enter resume … esc exit … ↑/↓ browse".
        if s.text(h).contains("enter resume") {
            return ScreenState::Menu { menu: MenuKind::Picker, dismiss: None };
        }
        if s.last_nonblank() == Some(h) {
            if let Some(d) = trust(s, h).or_else(|| legend(s.text(h)).and_then(|_| hooks_prompt(s, h))) {
                return ScreenState::Dialog { dialog: d };
            }
        }
        if let Some((top, hint)) = hint_at(s, h) {
            if hint.starts_with("enter submit") {
                return question_editor(s, top);
            }
            // A 0.177 legend worded like an older hint ("t trust · esc
            // back", one event's hooks) over no options: a view, as any
            // legend no reader knows.
            return match dialog(s, top, &hint) {
                ScreenState::Unknown { why: "dialog_without_options" } if legend(s.text(h)).is_some() => unknown_legend(s, h),
                d => d,
            };
        }
    }
    if let Some(d) = queued_questions(s) {
        return ScreenState::Dialog { dialog: d };
    }
    if let Some(h) = end.filter(|&h| legend(s.text(h)).is_some()) {
        return unknown_legend(s, h);
    }
    input(s)
}

/// The panel `/status` opens in place of the input box (observed 0.175 at
/// 119 columns, idle and during a turn): the title, the tab strip, a blank
/// row, the active tab's rows (`›` before the one the cursor is on, once
/// ↑/↓ moved it), blank rows, and the key legend as the screen's last row:
///
/// ```text
///   >_ Session status                                          v0.175.0
///
///    Overview   Configuration   Session
///
///   Collaboration mode:  Default
/// › Session:             00000000-0000-4000-8000-000000000001
///
///   ←/→ tabs · ↑/↓/j/k select · enter copy · c copy all · esc close
/// ```
///
/// Returns (the tab strip's row, the legend's row): the tab's rows are
/// between them. Keys go into the panel (Esc closes it and gives the input
/// box back as it was): read as a picker.
fn status_overlay(s: &Screen) -> Option<(usize, usize)> {
    let legend = s.last_nonblank()?;
    let l = s.text(legend).trim();
    if !(l.starts_with("←/→ tabs") && l.ends_with("esc close")) {
        return None;
    }
    let title = (legend.saturating_sub(40)..legend).rev().find(|&i| {
        let t = s.text(i).trim_start();
        t.starts_with(">_ Session status") && !s.text(i).starts_with('›')
    })?;
    // The tab strip: the first row under the title, after one blank row.
    let tabs = (title + 1..legend).find(|&i| !s.rows[i].is_blank())?;
    let words: Vec<&str> = s.text(tabs).split_whitespace().collect();
    if words != ["Overview", "Configuration", "Session"] {
        return None;
    }
    Some((tabs, legend))
}

/// The full id of the conversation `/status` names on its Session tab
/// (0.175): the panel's only row "Session:  <uuid>" (`›` before it when
/// the cursor is on it), a whole UUID and nothing else on the row. Nothing
/// when the panel is not shown, on another tab, or the id is not whole (cut
/// by a narrow pane).
pub fn status_session(s: &Screen) -> Option<String> {
    let (tabs, legend) = status_overlay(s)?;
    let mut found = None;
    for i in tabs + 1..legend {
        let t = s.text(i);
        let t = t.strip_prefix('›').unwrap_or(t).trim();
        let Some(v) = t.strip_prefix("Session:") else { continue };
        if found.is_some() {
            return None;
        }
        let v = v.trim();
        found = Some(uuid(v).then(|| v.to_owned())?);
    }
    found
}

/// Whether the screen shows the `/status` panel (its title, tab strip and
/// key legend together; any tab).
pub fn status_panel(s: &Screen) -> bool {
    status_overlay(s).is_some()
}

/// The session header Codex draws at the top of a conversation
/// (`>_ OpenAI Codex (v0.177.3)`, its directory on the row under it).
fn session_header(t: &str) -> bool {
    let t = t.trim();
    t.starts_with(">_ ") && t.contains("Codex (v")
}

/// A transcript cell's first row: the echo of a message (`›`) or the
/// agent's output (`•`), at column 0.
fn cell_row(t: &str) -> bool {
    prompt_mark(t) || t == "•" || t.starts_with("• ")
}

/// The screen shows a new conversation with nothing in it: the input box,
/// and between it and the lowest session header no message and no output
/// (after `/new`, which draws the header for the new thread under the old
/// transcript: inferred from the startup screen, not seen). A screen
/// without a header in view, or with a dialog or menu, is not.
pub fn fresh_transcript(s: &Screen) -> bool {
    if !matches!(read(s), ScreenState::Input { .. }) {
        return false;
    }
    let Some(c) = composer::find(s, &BOX) else { return false };
    let Some(h) = (0..c.first()).rev().find(|&i| session_header(s.text(i))) else { return false };
    (h + 1..c.first()).all(|i| !cell_row(s.text(i)))
}

/// The newest message the transcript shows: the lowest `›` row above the
/// input box with its continuation rows (indented by two), joined; one
/// above the lowest session header is the previous conversation's.
fn last_echo(s: &Screen) -> Option<String> {
    let c = composer::find(s, &BOX)?;
    let from = (0..c.first()).rev().find(|&i| session_header(s.text(i))).map_or(0, |h| h + 1);
    let top = (from..c.first()).rev().find(|&i| prompt_mark(s.text(i)))?;
    let mut text = s.text(top).strip_prefix('›').unwrap_or("").trim().to_owned();
    for i in top + 1..c.first() {
        let t = s.text(i);
        if s.rows[i].is_blank() || !t.starts_with("  ") {
            break;
        }
        text.push(' ');
        text.push_str(t.trim());
    }
    Some(text)
}

/// The screen shows the thread named `name` (a part of the status line
/// under the input box: `<model> · <dir> · <thread name>`) or
/// whose newest user message is `last_user` (the transcript's lowest
/// echo, white space aside). Names and messages need not be unique: the
/// caller asks every terminal and uses the answer only when one agrees.
pub fn shows_thread(s: &Screen, name: Option<&str>, last_user: Option<&str>) -> bool {
    if !matches!(read(s), ScreenState::Input { .. }) {
        return false;
    }
    let name = name.map(str::trim).filter(|n| !n.is_empty());
    let named = name.is_some_and(|n| {
        status_rows(s).is_some_and(|rows| rows.iter().any(|r| r.trim_start().split("  ").next().unwrap_or("").split(" · ").any(|p| p.trim() == n)))
    });
    let said = last_user.map(squash).filter(|u| !u.is_empty());
    named || said.is_some_and(|u| last_echo(s).is_some_and(|e| squash(&e) == u))
}

/// A whole UUID: 8-4-4-4-12 hex digits.
fn uuid(v: &str) -> bool {
    let parts: Vec<&str> = v.split('-').collect();
    parts.len() == 5 && parts.iter().zip([8, 4, 4, 4, 12]).all(|(p, n)| p.len() == n && p.chars().all(|c| c.is_ascii_hexdigit()))
}

/// The key an `edit_queued_message` binding is shown as ("⇧←"), as the
/// backend names it. Only one modifier with an arrow (the bindings Codex
/// offers for it); anything else is not pressed. Codex labels keys per
/// platform (`key_hint.rs` at `rust-v0.172.0`): "⇧←", "⌥←", "⌃←" on macOS;
/// "shift+←", "alt+←", "^←" on Linux; "ctrl+←" elsewhere. Spelled-out
/// arrows ("shift+left", "S-Left") are accepted too.
fn open_key(shown: &str) -> Option<&'static str> {
    let s = shown.trim().to_ascii_lowercase();
    let (m, k) = if let Some(k) = s.strip_prefix('⇧') {
        ("shift", k)
    } else if let Some(k) = s.strip_prefix('⌥') {
        ("alt", k)
    } else if let Some(k) = s.strip_prefix('⌃').or_else(|| s.strip_prefix('^')) {
        ("ctrl", k)
    } else {
        let (m, k) = s.split_once(['+', '-'])?;
        let m = match m.trim() {
            "shift" | "s" => "shift",
            "alt" | "option" | "opt" | "m" => "alt",
            "ctrl" | "control" | "c" => "ctrl",
            _ => return None,
        };
        (m, k)
    };
    let arrow = match k.trim() {
        "←" | "left" => "left",
        "→" | "right" => "right",
        "↑" | "up" => "up",
        "↓" | "down" => "down",
        _ => return None,
    };
    Some(match (m, arrow) {
        ("shift", "left") => "shift+left",
        ("shift", "right") => "shift+right",
        ("shift", "up") => "shift+up",
        ("shift", "down") => "shift+down",
        ("alt", "left") => "alt+left",
        ("alt", "right") => "alt+right",
        ("alt", "up") => "alt+up",
        ("alt", "down") => "alt+down",
        ("ctrl", "left") => "ctrl+left",
        ("ctrl", "right") => "ctrl+right",
        ("ctrl", "up") => "ctrl+up",
        _ => "ctrl+down",
    })
}

/// Codex 0.172's collapsed question queue right above the input box:
/// "  ? N question(s)[ · 17s]", "    <key> to answer", under the "• Queued
/// follow-up inputs" header (queued messages "↳ …" may stand between).
fn queued_questions(s: &Screen) -> Option<Dialog> {
    let last = s.last_nonblank()?;
    // The box's first row (its upper rule, or its `›` row; the lowest `›`
    // row when the box is not read).
    let top = composer::find(s, &BOX).map(|c| c.first()).or_else(|| (0..=last).rev().find(|&i| prompt_mark(s.text(i))))?;
    let mut i = top;
    while i > 0 && s.rows[i - 1].is_blank() {
        i -= 1;
    }
    if i == 0 {
        return None;
    }
    let mut key: Option<String> = None;
    let t = s.text(i - 1);
    if t.starts_with("    ") {
        key = Some(t.trim().strip_suffix(" to answer")?.trim().to_owned());
        i -= 1;
    }
    if i == 0 {
        return None;
    }
    let q = s.text(i - 1).strip_prefix("  ? ")?;
    // "1 question", then " · 17s" while it counts down.
    let count = q.split(" · ").next()?;
    let (n, word) = count.split_once(' ')?;
    let n: u32 = n.parse().ok()?;
    if n == 0 || !matches!(word, "question" | "questions") {
        return None;
    }
    // The header, above any queued messages.
    let mut h = i - 1;
    loop {
        if h == 0 || s.rows[h - 1].is_blank() || top - h > 30 {
            return None;
        }
        h -= 1;
        if s.text(h) == "• Queued follow-up inputs" {
            break;
        }
    }
    let opens_with = key.as_deref().and_then(open_key);
    // The box under the panel (a plain read cannot tell the placeholder from a draft).
    let input_below = match input(s) {
        ScreenState::Input { input } => Some(input),
        _ => Some(InputBox::Unreadable),
    };
    // Codex handles the key before its input box whenever no popup or
    // view is open (`ChatWidget::handle_question_key` at `rust-v0.172.0`):
    // a draft in the box (or a box a text-only read cannot tell from the
    // placeholder) is kept and does not change what the key does. A menu
    // over the box would take the key. The questions, one or several, are
    // answered one after the other in the editor the key opens
    // ([`QueueWalk`]).
    let answer_in_terminal = if opens_with.is_none() {
        Some("open_key_unknown")
    } else if matches!(input(s), ScreenState::Menu { .. }) {
        Some("menu_open")
    } else {
        None
    };
    Some(Dialog {
        requester: None,
        kind: DialogKind::Question,
        title: "Question".into(),
        question: None,
        subject: Vec::new(),
        options: Vec::new(),
        selected: None,
        chosen: None,
        on_submit: false,
        confirm: Confirm::Enter,
        horizontal: false,
        esc: EscMeaning::Unknown,
        progress: Some(count.to_owned()),
        answer_in_terminal,
        opens_with,
        input_below,
        pages: None,
        form: None,
        ends: None,
    })
}

/// Codex 0.172's open question editor (hint "enter submit   ⌃] skip   ⇧→
/// main prompt[   ⇧← next question]"): "1 of 2" when there are several,
/// the question, the options with "Other" (typed text) last, or the
/// placeholder of a question without options. Enter submits the selected
/// option (only that question: the next one is shown after it); Esc
/// collapses the editor (text typed into "Other" is kept). Text typed into
/// "Other" ([`QueueWalk`]) replaces its label on the row; the row is read
/// as "Other" all the same, the text as its description.
fn question_editor(s: &Screen, h: usize) -> ScreenState {
    // A question without options (observed 0.177.3) shows one text field,
    // "Type your answer" (faint) until text is pasted: read as one row that
    // takes text ([`FIELD`]), the text it holds as its description.
    let mut field = None;
    let (first, opts) = match options_above(s, h) {
        Some(x) => x,
        None => {
            let mut i = h;
            while i > 0 && s.rows[i - 1].is_blank() {
                i -= 1;
            }
            if i == 0 {
                return ScreenState::Unknown { why: "question_without_header" };
            }
            let row = s.text(i - 1);
            let t = row.trim();
            let col = row.chars().count() - row.trim_start().chars().count();
            // The placeholder is faint; a text-only read takes its words for it.
            let placeholder = t == FIELD && s.rows[i - 1].faint_from(col) != Some(false);
            field = Some((!placeholder).then(|| squash(t)));
            (i - 1, Vec::new())
        }
    };
    let mut block: Vec<(usize, String)> = Vec::new();
    let mut i = first;
    let mut blanks = 0;
    while i > 0 && block.len() < 16 {
        let t = s.text(i - 1);
        if t.trim().is_empty() {
            blanks += 1;
            if blanks >= 2 && !block.is_empty() {
                break;
            }
        } else {
            if !t.starts_with("  ") {
                break;
            }
            blanks = 0;
            block.push((i - 1, t.trim().to_owned()));
        }
        i -= 1;
    }
    block.reverse();
    let is_progress = |l: &str| {
        let w: Vec<&str> = l.split(' ').collect();
        w.len() == 3 && w[1] == "of" && w[0].parse::<u32>().is_ok() && w[2].parse::<u32>().is_ok()
    };
    let progress = block.iter().position(|(_, l)| is_progress(l));
    let rest = match progress {
        Some(p) => &block[p + 1..],
        None => &block[..],
    };
    let q = join_wrapped(rest).join(" ");
    if q.is_empty() {
        return ScreenState::Unknown { why: "question_without_header" };
    }
    let n = opts.len();
    let options: Vec<ShownOption> = opts
        .iter()
        .enumerate()
        .map(|(k, (_, d, text))| {
            // Codex adds "Other" last: a typed answer. Text typed into it
            // takes the label's place on the row ("› 3. aux", 0.175); the
            // row stays "Other", the text it holds is its description.
            // Its label alone ("Other", faint while the cursor is on it) is
            // the empty row.
            let other = k + 1 == n;
            let shown = squash(text);
            let held = (other && shown != "Other").then_some(shown.clone());
            ShownOption {
                label: if other { "Other".into() } else { shown },
                digit: Some(*d),
                key: None,
                description: held,
                takes_text: other,
                ends_agent: false,
                ..Default::default()
            }
        })
        .collect();
    let mut options = options;
    let mut selected = opts.iter().position(|o| o.0);
    if let Some(held) = field {
        options.push(ShownOption { label: FIELD.into(), takes_text: true, description: held, ..Default::default() });
        selected = Some(0);
    }
    // A question that takes typed text only: answered by [`QueueWalk`] when
    // other questions are queued with it, else in the terminal.
    let answer_in_terminal = if !options.iter().any(|o| o.digit.is_some()) {
        Some("no_options")
    } else if selected.is_none() {
        Some("selection_unreadable")
    } else {
        None
    };
    ScreenState::Dialog {
        dialog: Dialog {
            requester: None,
            kind: DialogKind::Question,
            title: "Question".into(),
            question: Some(q),
            subject: Vec::new(),
            options,
            selected,
            chosen: None,
            on_submit: false,
            confirm: Confirm::Enter,
            horizontal: false,
            esc: EscMeaning::Back,
            progress: progress.map(|p| block[p].1.clone()),
            answer_in_terminal,
            opens_with: None,
            input_below: None,
            pages: None,
            form: None,
            ends: None,
        },
    }
}

/// A question's notes, open (observed on Codex 0.170: Tab, or
/// Enter on "None of the above"): "› Add notes" (the placeholder, faint) or
/// "› <text>" between the options and the hint, which then says "tab or esc
/// to clear notes". Codex 0.175 draws the notes between two rules of `─`
/// indented like the options, right under the option row and right above
/// the hint:
///
/// ```text
///   › 3. None of the above  Optionally, add details in notes (tab)
///   ──────────────────────────────────────────────
///   › violet café / #2
///   ──────────────────────────────────────────────
///   tab or esc to clear notes | enter to submit answer
/// ```
///
/// Returns (the row the options end above: the notes' first row, or their
/// upper rule; the text: "" for the placeholder).
fn notes_above(s: &Screen, h: usize) -> Option<(usize, String)> {
    let mut bottom = h;
    while bottom > 0 && s.rows[bottom - 1].is_blank() {
        bottom -= 1;
    }
    // The lower rule (0.175): the notes end above it, the upper one stands
    // above them.
    let ruled = bottom > 0 && notes_rule(s.text(bottom - 1));
    if ruled {
        bottom -= 1;
    }
    let top = (bottom.saturating_sub(6)..bottom).rev().find(|r| s.text(*r).trim_start().starts_with('›') && option_row(s.text(*r)).is_none())?;
    if (top..bottom).any(|r| s.rows[r].is_blank() || notes_rule(s.text(r))) {
        return None;
    }
    let start = if ruled {
        if top == 0 || !notes_rule(s.text(top - 1)) {
            return None;
        }
        top - 1
    } else {
        top
    };
    let row = s.text(top);
    let first = row.trim_start().trim_start_matches('›').trim();
    let col = row.chars().count() - row.trim_start().trim_start_matches('›').trim_start().chars().count();
    // The placeholder is faint; a text-only read takes "Add notes" for it.
    let placeholder = first == "Add notes" && s.rows[top].faint_from(col) != Some(false);
    let mut text = if placeholder { String::new() } else { first.to_owned() };
    for r in top + 1..bottom {
        text.push(' ');
        text.push_str(s.text(r).trim());
    }
    Some((start, text))
}

/// The question of form `f` as a field ([`ask::Field`]) when the screen
/// shows it whole, for a question the record does not hold
/// ([`ask::check`]): a form of one question ("Question 1/1", no hint to
/// move between questions), each option on one row of its own down to "None
/// of the above" (rows `first..end`, above the hint or the notes: no option
/// wrapped onto a second row, as a narrow pane wraps it, where its label and
/// description cannot be told apart; no scroll mark, no "option k/N" tip
/// in the hint, as a short pane shows when it hides options), the question
/// read (Codex drops the "Question" row first when the question does not
/// fit). Only the options are its choices: "None of the above" takes
/// notes, typed in the terminal (`ask::check`).
fn whole_question(s: &Screen, first: usize, end: usize, hint: &str, d: &Dialog, f: &ask::Form) -> Option<ask::Field> {
    if f.count != 1 || f.place != Some(ask::Place::Question(0)) || hint.contains("navigate questions") {
        return None;
    }
    if hint.split('|').any(|p| p.trim().to_ascii_lowercase().starts_with("option ")) {
        return None;
    }
    let w = f.write_in.filter(|w| *w > 0)?;
    if (first..end).filter(|&r| !s.rows[r].is_blank()).count() != d.options.len() {
        return None;
    }
    let question = d.question.clone().filter(|q| !q.trim().is_empty())?;
    Some(ask::Field { question, multi: false, rows: (0..w).collect(), other: Some(w), text: false, summary: false })
}

/// A rule around Codex 0.175's notes: a row of `─` after the options'
/// indentation (at most six columns in, like an option row).
fn notes_rule(t: &str) -> bool {
    let r = t.trim_start();
    t.len() - r.len() <= 6 && composer::plain_rule(r).is_some()
}

fn dialog(s: &Screen, h: usize, hint: &str) -> ScreenState {
    let (end, notes) = if hint.contains("clear notes") {
        match notes_above(s, h) {
            Some((r, t)) => (r, Some(t)),
            None => return ScreenState::Unknown { why: "notes_unreadable" },
        }
    } else {
        (h, None)
    };
    let Some((first, opts)) = options_above(s, end) else {
        return ScreenState::Unknown { why: "dialog_without_options" };
    };
    // Title, question and subject rows: the non-blank rows above the
    // options up to the transcript (a gap of two blank rows, or a row that
    // starts at column 0: transcript rows start with a mark).
    let mut block: Vec<(usize, String)> = Vec::new();
    let mut i = first;
    let mut blanks = 0;
    while i > 0 && block.len() < 16 {
        let t = s.text(i - 1);
        if t.trim().is_empty() {
            blanks += 1;
            if blanks >= 2 && !block.is_empty() {
                break;
            }
        } else {
            if !t.starts_with("  ") {
                break;
            }
            blanks = 0;
            block.push((i - 1, t.trim().to_owned()));
        }
        i -= 1;
    }
    block.reverse();
    let selected = opts.iter().position(|o| o.0);
    let options: Vec<ShownOption> = opts
        .iter()
        .map(|(_, n, text)| {
            let (label, description) = split_columns(text);
            let (label, key) = split_key(&label);
            ShownOption { label, digit: Some(*n), key, description, takes_text: false, ends_agent: false, ..Default::default() }
        })
        .collect();
    let mut d = Dialog {
        requester: None,
        kind: DialogKind::Other,
        title: String::new(),
        question: None,
        subject: Vec::new(),
        options,
        selected,
        chosen: None,
        on_submit: false,
        confirm: Confirm::Enter,
        horizontal: false,
        esc: EscMeaning::Unknown,
        progress: None,
        answer_in_terminal: None,
        opens_with: None,
        input_below: None,
        pages: None,
        form: None,
        ends: None,
    };
    if hint.contains(HINT_APPROVAL) {
        // "Would you like to run the following command?" / "… make the
        // following edits?"; then "Environment:", "Reason:", "$ cmd",
        // "Description:", "Destination:" rows.
        let t = block.iter().position(|(_, l)| l.ends_with('?'));
        let Some(t) = t else { return ScreenState::Unknown { why: "approval_without_title" } };
        d.kind = DialogKind::Permission;
        d.title = block[t].1.clone();
        d.subject = join_wrapped(&block[t + 1..]);
        // Esc is the option marked "(esc)": no, and the turn is aborted.
        d.esc = EscMeaning::AbortTurn;
    } else if hint.contains("enter to submit") {
        d.kind = DialogKind::Question;
        d.esc = if hint.contains("esc to interrupt") { EscMeaning::AbortTurn } else { EscMeaning::Unknown };
        let p = block.iter().position(|(_, l)| l.starts_with("Question "));
        let Some(p) = p else { return ScreenState::Unknown { why: "question_without_header" } };
        // A request that resolves itself shows " · auto-resolves in 59s" on
        // the same row (`request_user_input`, Codex 0.172; 0.177.3 in Default
        // mode from 60 s before its end, then resolved with no answer): the
        // countdown, not part of the dialog's identity (its `·` neither), or
        // the request would change when it starts.
        let (head, left) = block[p].1.split_once("auto-resolves").unwrap_or((block[p].1.as_str(), ""));
        let progress = head.trim_end().trim_end_matches('·').trim_end().to_owned();
        let ends = left.trim().strip_prefix("in ").and_then(super::countdown_secs).map(|in_secs| super::Ends { in_secs, with: None });
        d.title = "Question".into();
        let q = join_wrapped(&block[p + 1..]).join(" ");
        d.question = (!q.is_empty()).then_some(q);
        // A form ([`ask`]): "Question k/N[ (u unanswered)]", one page per
        // question, Codex's "None of the above" (typed notes) last.
        let mut words = progress.split_whitespace().skip(1);
        let kn = words.next().and_then(|w| w.split_once('/')).and_then(|(a, b)| Some((a.parse::<usize>().ok()?, b.parse::<usize>().ok()?)));
        let unanswered = progress.split_once('(').and_then(|(_, r)| r.split_whitespace().next()).and_then(|n| n.parse::<usize>().ok()).unwrap_or(0);
        if let Some((k, n)) = kn.filter(|(k, n)| *k >= 1 && k <= n) {
            let mut f = ask::Form::new(ask::FormAgent::Codex, Some(ask::Place::Question(k - 1)), n, d.options.len());
            f.write_in = d.options.iter().rposition(|o| o.label == "None of the above").filter(|i| i + 1 == d.options.len());
            if let Some(w) = f.write_in {
                d.options[w].takes_text = true;
            }
            f.entry = notes.clone();
            f.unanswered = Some(unanswered);
            // Enter on the last question sends them all ("enter to submit
            // all"; one question: "submit answer").
            f.sends = k == n;
            f.fields = whole_question(s, first, end, hint, &d, &f).into_iter().collect();
            d.form = Some(f);
        }
        d.progress = Some(progress);
        d.ends = ends;
    } else {
        // "enter select · esc back": the plan approval, or a picker the user
        // opened (model, effort, permissions).
        let Some((_, title)) = block.first().cloned() else {
            return ScreenState::Unknown { why: "select_without_title" };
        };
        if title.starts_with("Select ") || hint.contains("enter default") {
            return ScreenState::Menu { menu: MenuKind::Picker, dismiss: None };
        }
        d.title = title.clone();
        d.subject = join_wrapped(&block[1..]);
        if title == "Implement this plan?" {
            d.kind = DialogKind::PlanApproval;
            d.esc = EscMeaning::Back;
        } else if title == "Where should the new conversation run?" || title == "Where should the forked conversation run?" {
            // `/new` and `/fork` ask this first (observed on Codex 0.170):
            // current or new worktree, arrows and Enter.
            d.kind = DialogKind::Other;
            d.esc = EscMeaning::Back;
        } else {
            d.kind = DialogKind::Other;
            d.answer_in_terminal = Some("unknown_dialog");
        }
    }
    if d.selected.is_none() && d.answer_in_terminal.is_none() {
        d.answer_in_terminal = Some("selection_unreadable");
    }
    ScreenState::Dialog { dialog: d }
}

/// The folder trust prompt at Codex's first start in a folder (observed
/// 0.170 at 120 and 80 columns, with and
/// without the agent daemon): at the top of an otherwise blank screen, the
/// title "Folder access" (bold), the folder (wrapped at the width with no
/// break mark), a blank row, the question "Trust this folder? …" (wrapped),
/// a blank row, the options "› 1. Trust and continue" / "2. Back to Agent
/// Command Center", a blank row and the key hint "enter continue · esc
/// back" (at row `h`, the screen's last: [`read`]). "Back to Agent Command
/// Center" and Esc leave the folder for Codex's list of sessions: marked so
/// it is never offered or pressed, Esc not offered. Codex 0.177.4 adds
/// "⌃c quit" to the hint (Ctrl+C there ends Codex): an option of its own,
/// `ctrl+c` "Quit", the decline at launch.
fn trust(s: &Screen, h: usize) -> Option<Dialog> {
    if !continues(s.text(h)) {
        return None;
    }
    let (first, opts) = options_above(s, h)?;
    // Blocks of rows above the options, bottom up, split by blank rows:
    // the question, then the title with the folder under it.
    let mut blocks: Vec<Vec<String>> = Vec::new();
    let mut i = first;
    while i > 0 && blocks.len() < 2 {
        while i > 0 && s.rows[i - 1].is_blank() {
            i -= 1;
        }
        let mut b = Vec::new();
        while i > 0 && !s.rows[i - 1].is_blank() && b.len() < 8 {
            b.push(s.text(i - 1).trim().to_owned());
            i -= 1;
        }
        if b.is_empty() {
            break;
        }
        b.reverse();
        blocks.push(b);
    }
    let [question, head] = blocks.as_slice() else { return None };
    let question = question.join(" ");
    if !question.to_ascii_lowercase().starts_with("trust this folder") {
        return None;
    }
    let (title, folder) = head.split_first()?;
    let folder = folder.concat();
    let selected = opts.iter().position(|o| o.0);
    let mut options: Vec<ShownOption> = opts
        .iter()
        .map(|(_, n, text)| {
            let lower = text.to_ascii_lowercase();
            let leaves = lower.starts_with("back") || lower.contains("quit") || lower.contains("exit");
            // "Trust and continue": the trust is kept for later launches.
            let kind = if leaves {
                None
            } else if lower.starts_with("trust") {
                Some(OptionKind::AllowAlways)
            } else {
                Some(OptionKind::Other)
            };
            ShownOption { label: text.clone(), digit: Some(*n), ends_agent: leaves, kind, ..Default::default() }
        })
        .collect();
    let quit = legend(s.text(h)).and_then(|p| p.into_iter().find(|(k, _)| key_name(k) == Some("ctrl+c")));
    if let Some((_, words)) = quit {
        options.push(key_option("ctrl+c", words, OptionKind::Decline, true));
    }
    let subject = (!folder.is_empty()).then(|| format!("Folder: {folder}")).into_iter().collect();
    Some(keyed_dialog(DialogKind::Trust, title.clone(), Some(question), subject, options, selected))
}

/// The trust prompt's and the update menu's key hint: "enter continue · …".
fn continues(t: &str) -> bool {
    t.trim().to_ascii_lowercase().starts_with("enter continue")
}

/// A dialog of Codex's whose reader gives every option its kind (a trust
/// prompt, the update menu); Esc is offered only as an option of its own
/// (a key its legend names).
fn keyed_dialog(kind: DialogKind, title: String, question: Option<String>, subject: Vec<String>, options: Vec<ShownOption>, selected: Option<usize>) -> Dialog {
    Dialog {
        requester: None,
        kind,
        title,
        question,
        subject,
        options,
        selected,
        chosen: None,
        on_submit: false,
        confirm: Confirm::Enter,
        horizontal: false,
        esc: EscMeaning::Unknown,
        progress: None,
        answer_in_terminal: selected.is_none().then_some("selection_unreadable"),
        opens_with: None,
        input_below: None,
        pages: None,
        form: None,
        ends: None,
    }
}

// ---------------------------------------------------------------------------
// Key legends and the hook prompt (0.177)

/// A key legend row (Codex 0.177.4): two or more parts `<key> <words>`
/// joined by " · ", one of whose keys (split at `/`) is `enter` or `esc`
/// ("enter confirm · esc skip", "t trust all · enter review · esc close",
/// "space/enter toggle · esc back", "enter continue · esc back · ⌃c quit").
/// Codex draws the keys bold and the words faint; only the structure is
/// read, so a text-only read matches too. The parts as (key, words).
fn legend(t: &str) -> Option<Vec<(&str, &str)>> {
    let parts: Vec<(&str, &str)> = t.trim().split(" · ").map(|p| p.split_once(' ').map(|(k, w)| (k, w.trim()))).collect::<Option<_>>()?;
    let shaped = parts.len() >= 2 && parts.iter().all(|(k, w)| !k.is_empty() && !w.is_empty() && k.chars().count() <= 12);
    (shaped && parts.iter().any(|(k, _)| k.split('/').any(|x| x == "enter" || x == "esc"))).then_some(parts)
}

/// The backend's name of a key a legend shows, for the keys Yahui presses.
fn key_name(shown: &str) -> Option<&'static str> {
    Some(match shown {
        "enter" => "enter",
        "esc" => "esc",
        "⌃c" => "ctrl+c",
        _ => return None,
    })
}

/// An option carried out by one key its legend names; the legend's words
/// are its label ("quit" → "Quit").
fn key_option(key: &'static str, words: &str, kind: OptionKind, ends_agent: bool) -> ShownOption {
    let mut c = words.chars();
    let label = c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default();
    ShownOption { label, kind: Some(kind), act: OptionAct::Key(key), ends_agent, ..Default::default() }
}

/// The block of non-blank rows that ends right above row `end` (blank rows
/// between skipped), at most `max` rows: its first row, its rows trimmed.
fn block_above(s: &Screen, end: usize, max: usize) -> Option<(usize, Vec<String>)> {
    let mut i = end;
    while i > 0 && s.rows[i - 1].is_blank() {
        i -= 1;
    }
    let bottom = i;
    while i > 0 && !s.rows[i - 1].is_blank() && bottom - i < max {
        i -= 1;
    }
    (i < bottom).then(|| (i, (i..bottom).map(|r| s.text(r).trim().to_owned()).collect()))
}

/// The prompt Codex 0.177.4 shows at its start when hooks are new or
/// changed (observed at 28 to 120 columns), on an otherwise blank screen:
///
/// ```text
///   Hooks need review
///   3 hooks are new or changed.
///   Hooks can run outside the sandbox after you trust them.
///
///
/// › 1. Review hooks
///   2. Trust all and continue
///   3. Continue without trusting (hooks won't run)
///
///   enter confirm · esc skip
/// ```
///
/// The title bold, the count yellow ("1 hook is new or changed."), the note
/// faint; the cursor row in reverse video. A narrow pane wraps each line (a
/// row that ends a sentence ends one) and each label (continued under it).
/// "Review hooks" opens the hooks list, which Yahui does not read as a
/// request (a view in the terminal, [`unknown_legend`]): chosen in the
/// terminal. Esc continues without trusting, as the third option does: not
/// offered twice. Codex starts its session only once the prompt is
/// answered.
fn hooks_prompt(s: &Screen, h: usize) -> Option<Dialog> {
    let (first, opts) = options_above(s, h)?;
    let (_, block) = block_above(s, first, 12)?;
    let (title, text) = block.split_first()?;
    if title != "Hooks need review" || text.is_empty() {
        return None;
    }
    let mut lines: Vec<String> = Vec::new();
    let mut open = false;
    for r in text {
        match lines.last_mut() {
            Some(l) if open => {
                l.push(' ');
                l.push_str(r);
            }
            _ => lines.push(r.clone()),
        }
        open = !r.ends_with('.');
    }
    let options = opts
        .iter()
        .map(|(_, n, label)| {
            let (kind, in_terminal) = if label.starts_with("Review") {
                (OptionKind::Other, true)
            } else if label.starts_with("Trust") {
                (OptionKind::AllowAlways, false)
            } else if label.starts_with("Continue without") {
                (OptionKind::Skip, false)
            } else {
                return None;
            };
            Some(ShownOption { label: label.clone(), digit: Some(*n), kind: Some(kind), in_terminal, ..Default::default() })
        })
        .collect::<Option<Vec<_>>>()?;
    let selected = opts.iter().position(|o| o.0);
    Some(keyed_dialog(DialogKind::Trust, title.clone(), Some(lines.join("\n")), Vec::new(), options, selected))
}

/// Codex's update menu at its start (0.170; its shape written down in
/// `tests/fixtures/screens/codex/launch-update.txt`): "✨ Update available!
/// <this version> -> <the new one>", the release notes' line, the options
/// "Update now (runs …)" / "Skip" / "Skip until next version", and the key
/// hint "enter continue · esc skip" at row `h`. "Update now" installs the
/// new version (Codex ends to run the install command): chosen in the
/// terminal. Esc skips, as "Skip" does: not offered twice. Read at launch
/// only ([`launch`]); in a session it is a dialog no reader knows.
fn update_menu(s: &Screen, h: usize) -> Option<Dialog> {
    let hint = s.text(h).trim().to_ascii_lowercase();
    if !(continues(&hint) && hint.contains("esc skip")) {
        return None;
    }
    let (first, opts) = options_above(s, h)?;
    let (_, block) = block_above(s, first, 12)?;
    let (title, text) = block.split_first()?;
    let title = title.trim_start_matches('✨').trim();
    if !title.to_ascii_lowercase().starts_with("update available") {
        return None;
    }
    let options = opts
        .iter()
        .map(|(_, n, label)| {
            let lower = label.to_ascii_lowercase();
            let (kind, in_terminal) = if lower.starts_with("update") {
                (OptionKind::Other, true)
            } else if lower.starts_with("skip") {
                (OptionKind::Skip, false)
            } else {
                return None;
            };
            Some(ShownOption { label: label.clone(), digit: Some(*n), kind: Some(kind), in_terminal, ..Default::default() })
        })
        .collect::<Option<Vec<_>>>()?;
    let selected = opts.iter().position(|o| o.0);
    Some(keyed_dialog(DialogKind::Other, title.to_owned(), (!text.is_empty()).then(|| text.join("\n")), Vec::new(), options, selected))
}

/// A dialog or view drawn with a key legend (0.177, the legend at row `h`)
/// that no reader here knows: with numbered options above the legend, a
/// dialog answered in the terminal, titled by the first row of the block
/// above them; else a view not known (the hooks list, one event's hooks: in
/// the terminal). Never the input box (the `›` of its selected option or
/// row is no draft).
fn unknown_legend(s: &Screen, h: usize) -> ScreenState {
    let Some((first, opts)) = options_above(s, h) else { return ScreenState::Unknown { why: "unknown_view" } };
    let title = block_above(s, first, 16).and_then(|(_, b)| b.into_iter().next()).unwrap_or_default();
    let selected = opts.iter().position(|o| o.0);
    let options = opts.iter().map(|(_, n, text)| ShownOption { label: text.clone(), digit: Some(*n), ..Default::default() }).collect();
    ScreenState::Dialog {
        dialog: Dialog {
            requester: None,
            kind: DialogKind::Other,
            title,
            question: None,
            subject: Vec::new(),
            options,
            selected,
            chosen: None,
            on_submit: false,
            confirm: Confirm::Enter,
            horizontal: false,
            esc: EscMeaning::Unknown,
            progress: None,
            answer_in_terminal: Some("unknown_dialog"),
            opens_with: None,
            input_below: None,
            pages: None,
            form: None,
            ends: None,
        },
    }
}

/// Codex's screens while it starts (0.170, observed in test sessions;
/// written-down shapes in `tests/fixtures/screens/codex/launch-*`):
///
/// | Screen | Read as |
/// | --- | --- |
/// | the update menu: "Update available", "Update now" / "Skip" / "Skip until next version", "enter continue · esc skip" | `update`: "Skip" and "Skip until next version" offered; "Update now" chosen in the terminal |
/// | the folder trust prompt | `trust`: "Trust and continue" offered, "Back to Agent Command Center" not; 0.177's "⌃c quit" (`ctrl+c` "Quit") is the decline; a prompt without it has no way out (`no_way_out`: answered in the terminal) |
/// | the hook prompt (0.177) | `trust`: "Trust all and continue", "Continue without trusting"; "Review hooks" chosen in the terminal |
/// | the hooks list, one event's hooks (0.177; "Review hooks" chosen in the terminal) | unknown (`unknown_view`) |
/// | a dialog or view with 0.177's key legend no reader knows | unknown (its title quoted) |
/// | the sign-in choice: options "Sign in with …" | `signed_out` |
/// | the composer drawn while its app server starts (only "? for shortcuts" under the box, no status row) | starting |
/// | the input box | ready |
pub fn launch(s: &Screen) -> crate::launch::LaunchScreen {
    use crate::launch::{self as l, LaunchScreen};
    use yahui_protocol::agent::{LaunchReason, RequestKind};
    if let Some(d) = last_end(s).and_then(|h| update_menu(s, h)) {
        return l::ask(RequestKind::Update, d, None, None);
    }
    if let Some(detail) = sign_in(s) {
        return LaunchScreen::NeedsTerminal { reason: LaunchReason::SignedOut, detail };
    }
    if startup_composer(s) {
        return LaunchScreen::Starting;
    }
    l::from_reader(s, read(s))
}

/// The composer Codex draws while its app server starts (0.172.0 about
/// 0.4 s after the command, for up to about a second; 0.174.0 about 0.35 s
/// after; its trust prompt or sign-in can still follow): the input box with
/// its placeholder and only "? for shortcuts" under it (after a blank row in
/// 0.172, right under the lower rule in 0.174). The ready screen has its
/// status row (model, context, folder) and "← for agents" there. Read at
/// launch only: in a bound session, a box without a status row is one whose
/// status line the user turned off.
fn startup_composer(s: &Screen) -> bool {
    let (Some(last), Some(c)) = (s.last_nonblank(), composer::find(s, &BOX)) else { return false };
    c.below == Some(last) && s.text(last).trim() == "? for shortcuts" && matches!(input(s), ScreenState::Input { .. })
}

/// Codex's sign-in choice (an empty home): numbered options "Sign in with
/// ChatGPT", "Sign in with Device Code", "Sign in another way", each with
/// its explanation under it, "Press Enter to continue" below; the lowest on
/// the live screen. The line to quote: the choice's question, the nearest
/// row above the first such option.
fn sign_in(s: &Screen) -> Option<Option<String>> {
    let sign = |i: usize| option_row(s.text(i)).is_some_and(|(_, _, l)| l.starts_with("Sign in"));
    let lowest = s.lowest_from(live_from(s), sign)?;
    let from = lowest.saturating_sub(16);
    let first = (from..=lowest).find(|&i| sign(i))?;
    let above = (from..first).rev().map(|i| s.text(i).trim()).find(|t| !t.is_empty());
    Some(above.and_then(crate::launch::clip))
}

/// Rows of a dialog's text block with wrapped continuations joined: a row
/// that does not start a new field ("Key: …", "$ …") continues the previous
/// one when that one did not end a sentence.
fn join_wrapped(rows: &[(usize, String)]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut prev_row = usize::MAX;
    for (i, l) in rows {
        let new_field = l.starts_with("$ ") || l.split_once(": ").is_some_and(|(k, _)| !k.contains(' ') && k.len() < 24);
        match out.last_mut() {
            Some(last) if *i == prev_row.wrapping_add(1) && !new_field => {
                last.push(' ');
                last.push_str(l);
            }
            _ => out.push(l.clone()),
        }
        prev_row = *i;
    }
    out
}

/// A row that starts with Codex's prompt mark `›` at column 0.
fn prompt_mark(t: &str) -> bool {
    t == "›" || t.starts_with("› ")
}

/// A rule of Codex's input box (0.174): a row of `─` from column 0, as wide
/// as the pane (both rules alike; seen at 40 to 120 columns).
fn rule(t: &str) -> Option<usize> {
    composer::plain_rule(t)
}

/// The transcript's echo of a message: its `›` is faint on a tinted
/// background (0.170–0.174); the box's `›` is bold, not faint.
fn echo(r: &Row) -> bool {
    r.faint_at(0)
}

/// The row after the gap of a box without rules (0.170–0.172) is the bottom
/// pane's (the status line, the key hints), indented by two; the
/// transcript's next cell starts with its mark at column 0 ("• …", "■ …",
/// "─ Worked for …").
fn pane_row(t: &str) -> bool {
    t.starts_with("  ")
}

/// Codex's input box for the shared finder ([`composer`]): ruled (0.174)
/// or not (0.170–0.172). A draft's own blank lines are inside a ruled box;
/// a box without rules ends at the first one (what is typed after it is not
/// read; the first paragraph already tells a draft from the placeholder,
/// and a box with nothing on its first row is read by [`bare_box`]).
const BOX: composer::Spec = composer::Spec { marks: &['›'], upper_rule: rule, lower_rule: rule, max_rows: 40, echo, unruled: Some(pane_row), placeholder: Placeholder::Faint };

/// The input box: empty, a draft, or a menu over it.
fn input(s: &Screen) -> ScreenState {
    if s.last_nonblank().is_none() {
        return ScreenState::Unknown { why: "blank" };
    }
    let Some(c) = composer::find(s, &BOX) else {
        return ScreenState::Unknown { why: "no_input_box" };
    };
    let first = s.text(c.top).strip_prefix('›').unwrap_or("").trim_start();
    if menu_above(s, c.first(), first) {
        return ScreenState::Menu { menu: MenuKind::Slash, dismiss: None };
    }
    if first.is_empty() && (c.top + 1..=c.end).all(|i| s.rows[i].is_blank()) {
        return ScreenState::Input { input: bare_box(s, &c) };
    }
    // Codex shows a faint placeholder in an empty box (again once a draft
    // is deleted): only a styled read tells it from a draft.
    ScreenState::Input { input: composer::content(s, &c, BOX.placeholder) }
}

/// A menu drawn right above the box (its first row `first`; one blank row
/// may stand between): the slash menu (rows `› /name  …` / `  /name`) while
/// the box holds a slash command, or the `@` Mentions list, which ends with
/// its key legend ("enter/tab insert · esc close · ↑/↓ select · ←/→ filter",
/// 0.174) wherever the `@` stands in the draft.
fn menu_above(s: &Screen, first: usize, typed: &str) -> bool {
    let Some(i) = (first.saturating_sub(2)..first).rev().find(|&i| !s.rows[i].is_blank()) else { return false };
    let t = s.text(i);
    (typed.starts_with('/') && is_slash_row(t)) || (t.contains(" insert") && t.contains("esc close"))
}

/// A box with nothing on its rows: no text and no placeholder (Codex draws
/// its faint placeholder in an empty box, observed 0.170 to 0.174). A
/// draft whose first lines are empty looks the same: `›` alone, empty
/// rows, then the text further down. In a box without rules a text read
/// cannot tell that text from the status line (observed 0.170: `›`, two
/// blank rows, the draft, a blank row, the status line): empty only when
/// one blank row follows and then a row drawn as the bottom pane draws it
/// (coloured or faint: the status line's parts, "? for shortcuts"); typed
/// text is drawn plain. A ruled box with only blank rows holds line breaks
/// and no placeholder. Anything else, and every text-only read, is
/// `Unreadable`: never read as empty what could hold the user's text.
fn bare_box(s: &Screen, c: &Composer) -> InputBox {
    if !s.styled || c.lower.is_some() || c.below != Some(c.end + 2) {
        return InputBox::Unreadable;
    }
    let row = &s.rows[c.end + 2];
    let pane = row.text.chars().enumerate().any(|(i, c)| !c.is_whitespace() && (row.faint_at(i) || row.fg(i).is_some_and(|f| f != DEFAULT)));
    if pane {
        InputBox::Empty
    } else {
        InputBox::Unreadable
    }
}

fn is_slash_row(t: &str) -> bool {
    let r = t.strip_prefix('›').unwrap_or(t).trim_start();
    r.starts_with('/') && r[1..].chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
}

/// Codex's status line: the rows under the input box (Codex 0.170–0.174). Its
/// parts are the user's choice and order (`tui.status_line`, `/statusline`;
/// default `model-with-reasoning`, `current-dir`, `thread-name`), joined by
/// " · " (`STATUS_LINE_SEPARATOR`), cut with "…" when too wide, with
/// right-aligned indicators after a run of spaces; a narrow pane wraps it
/// over rows, at a separator or inside a part. A part is read by what
/// it is, never by its place (a directory, a branch or a thread name can
/// stand first):
///
/// - `model-with-reasoning`: "<model> <effort>[ <service tier>]", where
///   <model> is a name the agent is known to show (`Known::models`: the
///   model cache's display names and slugs, the recorded model; Codex shows
///   the cache's display name, else the slug) and <effort> one of Codex's
///   levels or "default" (no effort set: the model only);
/// - `model-name`: a known model name alone;
/// - `reasoning`: an effort word alone (read only when no other part names
///   the effort and no two parts disagree).
///
/// Nothing is read when the box or the line is not there (a dialog, a
/// menu), when no part names a known model or effort, or when two parts
/// disagree: the record's value is shown instead.
pub fn status_line(s: &Screen, known: &Known) -> Vec<(SettingCategory, String)> {
    let Some(rows) = status_rows(s) else { return Vec::new() };
    let mut models: Vec<String> = Vec::new();
    let mut efforts: Vec<String> = Vec::new();
    let mut bare: Vec<String> = Vec::new();
    for t in rows {
        // A row wrapped at a separator ends with "·" (0.174 at 40 columns).
        for chunk in t.split("  ").map(|c| c.trim().trim_end_matches('·').trim_end()).filter(|c| !c.is_empty()) {
            for part in chunk.split(" · ").map(str::trim) {
                // A part cut by the width is not read.
                if part.is_empty() || part.ends_with('…') {
                    continue;
                }
                if let Some((m, e)) = model_with_reasoning(part, known) {
                    models.push(m);
                    if let Some(e) = e {
                        efforts.push(e);
                    }
                } else if known.is_model(part) {
                    models.push(part.to_owned());
                } else if known.is_effort(part) {
                    bare.push(part.to_owned());
                }
            }
        }
    }
    let one = |mut v: Vec<String>| {
        v.sort();
        v.dedup();
        (v.len() == 1).then(|| v.remove(0))
    };
    let mut out = Vec::new();
    if let Some(m) = one(models) {
        out.push((SettingCategory::Model, m));
    }
    let effort = if efforts.is_empty() { one(bare) } else { one(efforts) };
    if let Some(e) = effort {
        out.push((SettingCategory::Effort, e));
    }
    out
}

/// "<known model> <effort>[ <tier>]" → (model, effort; `None` for "default").
fn model_with_reasoning(part: &str, known: &Known) -> Option<(String, Option<String>)> {
    let words: Vec<&str> = part.split(' ').collect();
    for tier in [0usize, 1] {
        if words.len() < 2 + tier {
            continue;
        }
        if tier == 1 && !words[words.len() - 1].chars().all(|c| c.is_ascii_lowercase()) {
            continue;
        }
        let e = words[words.len() - 1 - tier];
        let model = words[..words.len() - 1 - tier].join(" ");
        if !known.is_model(&model) {
            continue;
        }
        if e == "default" {
            return Some((model, None));
        }
        if known.is_effort(e) {
            return Some((model, Some(e.to_owned())));
        }
    }
    None
}

/// The status rows: the block of rows right under the input box (under
/// its lower rule, or after its gap), when the box is shown. Rows further
/// down (after another blank row) are not read.
fn status_rows(s: &Screen) -> Option<Vec<&str>> {
    if hint_row(s).is_some() {
        return None;
    }
    let first = composer::find(s, &BOX)?.below?;
    let rows = (first..s.rows.len()).take_while(|&i| !s.rows[i].is_blank()).map(|i| s.text(i)).collect();
    Some(rows)
}

/// The keys that answer question `k` of Codex's `request_user_input` form
/// (shown now as `d`) with `wants[k]` ([`ask`]; observed with 0.170 in Plan
/// mode, three questions):
///
/// - ↑/↓ move the cursor; Enter commits the option under it and shows the
///   next question with one fewer on "(n unanswered)"; on the last question
///   Enter sends every answer ("enter to submit all"), on a single one too;
/// - Enter on "None of the above" (Codex adds it to every question) opens
///   the notes instead ("› Add notes"); a paste goes into them; Enter
///   commits "None of the above" with the notes as the answer's text
///   (`"answers": ["None of the above", "user_note: …"]`);
/// - Esc interrupts the turn: never pressed. Codex's questions take one
///   choice; an option with notes beside it is not offered (an answer is
///   an option or text).
pub(crate) fn plan(k: usize, qs: &[Question], wants: &[ask::Want], _d: &Dialog, f: &ask::Form) -> Result<Vec<ask::Step>, (NotSentReason, &'static str)> {
    use ask::{Place, Step, Then};
    let at = Place::Question(k);
    let (q, want) = (&qs[k], &wants[k]);
    let Some(w) = f.write_in.filter(|w| *w == q.options.len()) else {
        return Err((NotSentReason::AnswerInTerminal, "the question's \"None of the above\" row is not where Yahui expects it; answer in the terminal"));
    };
    if f.entry.is_some() {
        return Err((NotSentReason::AnswerInTerminal, "the question's notes are open; finish in the terminal"));
    }
    let mut steps = Vec::new();
    match (want.choices.as_slice(), &want.text) {
        ([i], None) => steps.push(Step::Cursor { at, row: *i }),
        ([], Some(t)) => {
            steps.push(Step::Cursor { at, row: w });
            steps.push(Step::Key { at, key: "enter", then: Then::EntryOpen });
            steps.push(Step::Type { at, text: t.clone(), then: Then::Entry(t.clone()) });
        }
        _ => return Err((NotSentReason::OptionGone, "a question takes one of its options or text")),
    }
    steps.push(if k + 1 == qs.len() { Step::Send { at, key: "enter" } } else { Step::Key { at, key: "enter", then: Then::Arrive(Place::Question(k + 1)) } });
    Ok(steps)
}

/// The row of a question without options in the question editor
/// ([`question_editor`]): the words of its placeholder.
const FIELD: &str = "Type your answer";

/// Why a queue walk stopped after the agent took some of the answers.
const PARTLY: &str = "Codex took some of the answers; the questions left stay on the card";

/// Answering Codex's queued questions (`request_user_input_async`), one or
/// several, from one card in the question editor (observed 0.177.3: four
/// questions, one without options, 120 columns; 0.175: one question):
///
/// - the panel's key ("⇧← to answer") opens the editor on the first
///   question, at "1 of N" when there are several;
/// - Enter answers the question shown, and Codex takes that answer at once;
///   the editor then shows the next one at "1 of N-1" (no "k of N" row with
///   one left), and closes after the last;
/// - an option: the arrows onto it, then Enter; typed text on a question
///   with options: the cursor onto "Other", the paste (it takes the label's
///   place), the row read back, Enter; on a question without options: the
///   paste into its field, the field read back, Enter.
///
/// Each page is checked against the record's question before any key on
/// it (its text, its options and "Other", or the field; the "1 of N" row);
/// at the first screen it does not expect the walk presses nothing more.
/// Each Enter sends, so a stop after one has gone is `partly_answered`
/// and the request stays with the questions left. The last Enter is the
/// walk's [`Move::Submit`]: done when the editor went. The editor's keys
/// that move between pages are not used: they were seen only on pages with
/// nothing typed, and the one back from the first page leaves the editor,
/// so no check of every page goes before the first Enter.
///
/// A refusal after the walk's own keys, on the editor's first page, first
/// takes the editor back to the panel with that key (the footer's "⇧→ main
/// prompt" beside the panel's "⇧← to answer"; observed 0.177.3) and reads
/// the panel again: the terminal is left as the walk found it. A screen
/// that does not go back is refused all the same, saying the editor may be
/// open.
#[derive(Debug, Clone)]
pub struct QueueWalk {
    open: &'static str,
    /// The editor's key back to the main prompt on its first page.
    close: Option<&'static str>,
    /// The refusal reported once the editor is closed ([`QueueAt::Closing`]).
    refused: Option<(NotSentReason, &'static str)>,
    questions: Vec<Question>,
    wants: Vec<ask::Want>,
    /// Answers sent (each Enter but the last).
    taken: usize,
    at: QueueAt,
    before: Option<Dialog>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum QueueAt {
    Panel,
    /// The key that opens the editor, or an Enter that sent, went: the
    /// next page is due.
    Arriving,
    /// The arrows went to this row.
    Moving(usize),
    /// The text was pasted into this row.
    Typed(usize),
    /// A refusal: the key back to the panel went.
    Closing,
}

/// Why a walk refused, left Codex's question editor open and could not
/// close it.
const LEFT_OPEN: &str = "nothing was sent, and the question editor Yahui opened may still be open: finish in the terminal";

/// The question editor's key back to the main prompt on its first page:
/// the arrow the other way with the panel's key's modifier (observed with
/// ⇧← and ⇧→; the others inferred, checked by the read after it).
fn back_key(open: &'static str) -> Option<&'static str> {
    Some(match open {
        "shift+left" => "shift+right",
        "alt+left" => "alt+right",
        "ctrl+left" => "ctrl+right",
        _ => return None,
    })
}

/// `d` is the question editor's first page: "1 of N", or one question alone.
fn first_page(d: &Dialog) -> bool {
    d.kind == DialogKind::Question && d.opens_with.is_none() && d.form.is_none() && d.esc == EscMeaning::Back && d.progress.as_deref().is_none_or(|p| p.starts_with("1 of "))
}

impl QueueWalk {
    /// The walk that answers the collapsed panel `d` (filled from the
    /// record: "1 question" or "N questions" and the key that opens it)
    /// asking `questions` with `answers` (one per question; text prepared
    /// with [`super::answer_text`]). Refused before any key as
    /// [`ask::wants`] says, or when the panel does not count these
    /// questions.
    pub fn answer(d: &Dialog, questions: &[Question], answers: &[AnswerItem]) -> Result<QueueWalk, (NotSentReason, &'static str)> {
        let n = questions.len();
        let counted = n > 0 && d.progress.as_deref() == Some(format!("{n} question{}", if n == 1 { "" } else { "s" }).as_str());
        let Some(open) = d.opens_with.filter(|_| counted) else {
            return Err((NotSentReason::AnswerInTerminal, "the panel does not show these questions; answer in the terminal"));
        };
        let wants = ask::wants(questions, answers, true)?;
        Ok(QueueWalk { open, close: back_key(open), refused: None, questions: questions.to_vec(), wants, taken: 0, at: QueueAt::Panel, before: None })
    }

    /// The answers Codex took so far.
    pub fn taken(&self) -> usize {
        self.taken
    }

    /// `d` is the editor at the question due: the first not answered, at
    /// "1 of <left>" (no such row when one is left).
    fn shows(&self, d: &Dialog) -> bool {
        let Some(q) = self.questions.get(self.taken) else { return false };
        let left = self.questions.len() - self.taken;
        let rows = if q.options.is_empty() {
            d.options.len() == 1 && d.options[0].takes_text && d.options[0].label == FIELD
        } else {
            d.options.len() == q.options.len() + 1
                && d.options.iter().zip(&q.options).all(|(o, x)| !o.takes_text && squash(&o.label) == squash(&x.label))
                && d.options.last().is_some_and(|o| o.takes_text && o.label == "Other")
        };
        d.kind == DialogKind::Question
            && d.opens_with.is_none()
            && d.form.is_none()
            && d.progress == (left > 1).then(|| format!("1 of {left}"))
            && d.question.as_deref().map(squash) == Some(squash(&q.text))
            && rows
    }

    /// Stops: `partly_answered` once an answer went, else `why`; on the
    /// editor's first page `d`, which the walk's keys opened, after the key
    /// back to the panel ([`QueueAt::Closing`]).
    fn stop(&mut self, d: Option<&Dialog>, why: (NotSentReason, &'static str)) -> Move {
        let (r, m) = if self.taken > 0 { (NotSentReason::PartlyAnswered, PARTLY) } else { why };
        match (self.close, d) {
            (Some(k), Some(d)) if self.at != QueueAt::Panel && first_page(d) => {
                self.refused = Some((r, m));
                self.before = Some(d.clone());
                self.at = QueueAt::Closing;
                Move::Keys(vec![k])
            }
            _ => Move::Stop(r, m),
        }
    }

    /// Enter on the page `d`: one answer sent, or the last one.
    fn enter(&mut self, d: &Dialog) -> Move {
        self.before = Some(d.clone());
        if self.taken + 1 == self.questions.len() {
            return Move::Submit("enter");
        }
        self.taken += 1;
        self.at = QueueAt::Arriving;
        Move::Sends("enter")
    }

    /// The step on the page of the question due (`d` shows it).
    fn on_page(&mut self, d: &Dialog) -> Move {
        const MOVED: (NotSentReason, &str) = (NotSentReason::SelectionNotConfirmed, "the selection did not land on the answer; nothing more was pressed");
        let w = self.wants[self.taken].clone();
        let target = match (w.choices.as_slice(), &w.text) {
            ([i], None) => *i,
            ([], Some(_)) => d.options.len() - 1,
            _ => return self.stop(Some(d), (NotSentReason::OptionGone, "a question takes one of its options or text")),
        };
        let held = d.options[target].description.as_deref().filter(|_| d.options[target].takes_text);
        if let QueueAt::Typed(row) = self.at {
            let t = w.text.as_deref().unwrap_or_default();
            return match held {
                Some(h) if row == target && d.selected == Some(row) && ask::bare(h) == ask::bare(t) => self.enter(d),
                None => Move::Again,
                Some(_) => self.stop(Some(d), (NotSentReason::AnswerInTerminal, "the answer's row does not show the text Yahui typed; nothing was sent: finish in the terminal")),
            };
        }
        if let QueueAt::Moving(row) = self.at {
            if d.selected != Some(row) {
                return if self.before.as_ref() == Some(d) { Move::Again } else { self.stop(Some(d), MOVED) };
            }
        }
        if held.is_some() {
            return self.stop(Some(d), (NotSentReason::AnswerInTerminal, "the question holds text typed in the terminal; finish in the terminal"));
        }
        match d.selected {
            Some(c) if c == target => match w.text {
                Some(t) => {
                    self.at = QueueAt::Typed(target);
                    self.before = Some(d.clone());
                    Move::Type(t)
                }
                None => self.enter(d),
            },
            Some(c) => {
                self.at = QueueAt::Moving(target);
                self.before = Some(d.clone());
                Move::Keys(arrows_for(d, c, target))
            }
            None => self.stop(Some(d), (NotSentReason::SelectionNotConfirmed, "the selection is not readable")),
        }
    }
}

impl Walk for QueueWalk {
    fn next(&mut self, s: &ScreenState) -> Move {
        if self.at == QueueAt::Panel {
            return match s.dialog().filter(|d| d.opens_with == Some(self.open)) {
                Some(d) => {
                    self.before = Some(d.clone());
                    self.at = QueueAt::Arriving;
                    Move::Keys(vec![self.open])
                }
                None => Move::Stop(NotSentReason::RequestGone, "the questions went away"),
            };
        }
        if self.at == QueueAt::Closing {
            let (r, m) = self.refused.clone().expect("a refusal before the key back");
            return match s.dialog() {
                Some(d) if self.before.as_ref() == Some(d) => Move::Again,
                // The panel again, or no queue left: as the walk found it.
                Some(d) if d.opens_with != Some(self.open) => Move::Stop(r, if self.taken > 0 { PARTLY } else { LEFT_OPEN }),
                _ => Move::Stop(r, m),
            };
        }
        let Some(d) = s.dialog() else {
            return self.stop(None, (NotSentReason::RequestGone, "the questions went away"));
        };
        if !self.shows(d) {
            if self.before.as_ref() == Some(d) {
                return Move::Again;
            }
            return self.stop(Some(d), (NotSentReason::AnswerInTerminal, "the question shown is not the one the record asks next; nothing was sent: finish in the terminal"));
        }
        self.on_page(d)
    }

    fn stalled(&self) -> (NotSentReason, &'static str) {
        if self.taken > 0 {
            return (NotSentReason::PartlyAnswered, PARTLY);
        }
        match self.at {
            QueueAt::Panel | QueueAt::Arriving => (NotSentReason::AnswerInTerminal, "the question editor did not open as Yahui expected; nothing was sent: finish in the terminal"),
            QueueAt::Moving(_) => (NotSentReason::SelectionNotConfirmed, "the selection did not land on the answer; nothing was sent"),
            QueueAt::Typed(_) => (NotSentReason::AnswerInTerminal, "the typed text did not show; nothing was sent: finish in the terminal"),
            QueueAt::Closing => (self.refused.clone().map_or(NotSentReason::AnswerInTerminal, |(r, _)| r), LEFT_OPEN),
        }
    }
}
