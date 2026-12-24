//! Antigravity CLI's screen (written against agy 1.5.18, checked up to
//! 1.5.32; constructed-equivalent captures in `tests/fixtures/screens/agy/`).
//!
//! agy draws its input box between two full-width `─` rules: prompt rows
//! `> …` (continuation rows indented; from 1.5.32 an empty box holds a
//! faint placeholder after the mark, [`BOX`]), the footer under the lower
//! rule (left
//! "? for shortcuts", "esc to cancel" while it works, empty with a draft;
//! right "[mode · ]model[ · effort]" ending at the pane's edge; a
//! `statusLine` command's output replaces it or follows it). The transcript separates turns with shorter `─`
//! rules and echoes each prompt as `> …`; the box is the lowest prompt row
//! with a rule right above it and one as wide under it ([`composer`]), at
//! any pane width; what is drawn under it is not read, nor a notice above
//! its upper rule (1.5.32: rows with a `┃` bar, "esc to dismiss").
//!
//! | Screen | Anchor (the lowest on the live screen) |
//! | --- | --- |
//! | input box | the lowest prompt row, between two rules as wide as the pane; empty when every cell after the mark is faint (1.5.32's placeholder) or there is none |
//! | slash menu | rows under the box, then `↑/↓ Navigate · enter Select · tab Complete` |
//! | dialog (command, file creation, file edit, question) | no box; numbered options `> 1. …` above a `↑/↓ Navigate · …` hint row; the title above a full-width rule ("Command", "Create file", "Pending edit", "Question") |
//! | a question's write-in entry | "Your answer:" under the options, the text typed, then `enter Submit[ All] · esc Back` |
//! | folder trust | "Do you trust the contents of this project?", unnumbered options, `↑/↓ Navigate · enter Confirm` |
//! | full-screen pickers (`/config`, `/model`, `/resume`, `/help`) | a `Keyboard: …` key row |
//! | feedback survey (a picker: sending waits for the box) | a row of `[d] label` choices with `[0]`, a question above it, no prompt row under it ([`survey`]) |
//!
//! Under a dialog's or picker's key row agy draws its footer, and a
//! `statusLine` command's output (any number of rows) under that: nothing
//! there is read, and no anchor is looked for at a distance from the
//! bottom. A key row above the input box is the transcript's ([`live_from`]).
//!
//! The selection is the `> ` mark (readable without styles). agy's docs
//! describe its dialogs with digits; the arrow keys and Enter answer them
//! (observed on every dialog above), so they are answered that way. Option
//! labels that hold line breaks (a multi-line command in "always allow
//! for commands that start with …") continue on rows at column 0.

use super::composer;
use super::*;
use unicode_width::UnicodeWidthStr;
use yahui_protocol::agent::{Delivery, NotSentReason, Question};

/// A row made only of `─` ([`composer::plain_rule`]): agy draws its rules
/// as wide as the pane (39 cells in a 39-column pane, 1.5.27).
fn rule_len(t: &str) -> Option<usize> {
    composer::plain_rule(t)
}

/// Where the live part of the screen starts ([`Screen::lowest_from`]):
/// under the input box's prompt row when the box is found, else the top.
fn live_from(s: &Screen) -> usize {
    composer::find(s, &BOX).map_or(0, |c| c.first() + 1)
}

/// A row of agy's background-task panel, drawn between further rules
/// under the input box: a task (`● [time] … running`), or `↓ N more` when
/// more tasks run than the panel shows (1.6.4: after four or fewer rows).
fn task_panel_row(t: &str) -> bool {
    let t = t.trim();
    let more = t.strip_prefix("↓ ").and_then(|r| r.strip_suffix(" more")).is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    t.starts_with("● [") || more
}

/// The input box's own footer and its right part, found from the box: the
/// first row under the lower rule `lower` that is not blank, a rule or a
/// background-task panel row ([`task_panel_row`]). It is agy's footer only when
/// its right part ends at the pane's right edge (as wide as the rule) after
/// a run of two or more spaces. A `statusLine` command's output is drawn
/// from column 0, either instead of that row (custom only: the first row
/// is not right-aligned, so there is no footer) or on the rows under it
/// (`stack_with_default`: never read).
fn box_footer(s: &Screen, lower: usize) -> Option<&str> {
    let width = rule_len(s.text(lower))?;
    let row = (lower + 1..s.rows.len()).find(|&i| {
        let t = s.text(i);
        !s.rows[i].is_blank() && rule_len(t).is_none() && !task_panel_row(t)
    })?;
    let t = s.text(row).trim_end();
    if t.width() != width {
        return None;
    }
    let gap = t.rfind("  ")?;
    Some(t[gap..].trim()).filter(|r| !r.is_empty())
}

/// The key row a dialog, menu or picker ends with.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Keys {
    /// `Keyboard: …`: a full-screen picker.
    Picker,
    /// `↑/↓ Navigate · …`: a dialog, the folder trust or the slash menu.
    Hint(String),
    /// `enter Submit[ All] · esc Back`: a question's write-in entry.
    Entry(String),
}

/// The lowest key row on the live screen, and its row.
fn keys(s: &Screen) -> Option<(usize, Keys)> {
    let kind = |i: usize| {
        let t = s.text(i).trim();
        if t.starts_with("Keyboard: ") {
            Some(Keys::Picker)
        } else if t.starts_with("↑/↓ Navigate") {
            Some(Keys::Hint(t.to_owned()))
        } else if t.starts_with("enter Submit") && t.ends_with("esc Back") {
            Some(Keys::Entry(t.to_owned()))
        } else {
            None
        }
    };
    let i = s.lowest_from(live_from(s), |i| kind(i).is_some())?;
    Some((i, kind(i)?))
}

/// One option row: (selected, digit, label).
fn option_row(t: &str) -> Option<(bool, Option<u32>, String)> {
    let (sel, rest) = if let Some(r) = t.strip_prefix("> ") {
        (true, r)
    } else if let Some(r) = t.strip_prefix("  ") {
        (false, r)
    } else {
        return None;
    };
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        return None;
    }
    let label = rest[digits.len()..].strip_prefix(". ")?;
    Some((sel, digits.parse().ok(), label.trim_end().to_owned()))
}

pub fn read(s: &Screen) -> ScreenState {
    if s.last_nonblank().is_none() {
        return ScreenState::Unknown { why: "empty_screen" };
    }
    match keys(s) {
        Some((_, Keys::Picker)) => return ScreenState::Menu { menu: MenuKind::Picker, dismiss: None },
        Some((h, Keys::Hint(text))) => {
            if text.contains("tab Complete") {
                return ScreenState::Menu { menu: MenuKind::Slash, dismiss: None };
            }
            if text.contains("enter Confirm") {
                return trust(s, h);
            }
            return dialog(s, h, &text, None);
        }
        Some((h, Keys::Entry(text))) => {
            if let Some((top, entry)) = write_in_entry(s, h) {
                return dialog(s, top, &text, Some(entry));
            }
        }
        None => {}
    }
    // agy's feedback survey in place of the input box: before the box is
    // looked for, so the transcript's last prompt echo and a rule a
    // `statusLine` command draws under it are not read as a box.
    if survey(s) {
        return ScreenState::Menu { menu: MenuKind::Picker, dismiss: Some(SURVEY_SKIP) };
    }
    // The input box ([`input_box`]). Background tasks add a panel under it
    // between further rules ([`task_panel_row`]).
    match composer::find(s, &BOX) {
        Some(c) => ScreenState::Input { input: composer::content(s, &c, BOX.placeholder) },
        None => ScreenState::Unknown { why: input_box(s).err().unwrap_or("no_input_box") },
    }
}

/// The input box's rules (upper, lower), by the shared finder
/// ([`composer`]): the lowest prompt row at column 0 (`>`, `!` in bash
/// mode), a full-width rule right above it and one as wide under it, no
/// rule between. What agy draws under it (its background-task panel
/// between further rules, the footer) is not part of it; the transcript's
/// rules are shorter and its prompts are above the box.
fn input_box(s: &Screen) -> Result<(usize, usize), &'static str> {
    if survey(s) {
        return Err("feedback_survey");
    }
    match composer::find(s, &BOX) {
        Some(composer::Composer { upper: Some(u), lower: Some(l), .. }) => Ok((u, l)),
        _ if s.rows.iter().filter(|r| rule_len(&r.text).is_some()).count() < 2 => Err("no_input_box"),
        _ => Err("no_prompt_row"),
    }
}

/// agy's feedback survey (observed 1.5.26, 1.5.27): it replaces the input
/// box after a turn, a question row ("How's the CLI experience so far? Help
/// us improve:") over a row of bracketed digit choices (`[1] Good  [2] Fine
/// [3] Bad  [0] Skip`), then agy's footer (and a `statusLine` command's
/// output). Recognised by its shape: a choice row of two or more `[d]
/// label` parts, among them `[0]`, with a non-blank row right above it,
/// anywhere on the screen with no prompt row (`>` at column 0) under it
/// (the box it gave way to comes back under it, so a survey row the
/// transcript keeps or quotes has one). A digit answers it, `0`, `1` or Enter takes it away and gives back an
/// empty box, a typed letter takes it away and starts a draft (observed).
/// A paste is taken by it too: a leading digit as the answer (`1 text`
/// leaves ` text` in the box), letters as a draft (1.5.27).
/// `0` (Skip) is its dismiss key: an empty box comes back about 110 ms
/// later and a paste after that lands whole (1.5.27).
fn survey(s: &Screen) -> bool {
    (1..s.rows.len()).rev().any(|i| survey_choices(s.text(i)) && !s.rows[i - 1].is_blank() && !(i + 1..s.rows.len()).any(|j| s.text(j).starts_with('>')))
}

/// The survey's Skip: answers nothing and gives back the empty box.
const SURVEY_SKIP: &str = "0";

/// `[1] Good  [2] Fine  [3] Bad  [0] Skip`: parts two or more spaces apart,
/// each `[digit] label`, one of them `[0]`.
fn survey_choices(t: &str) -> bool {
    let parts: Vec<&str> = t.trim().split("  ").map(str::trim).filter(|p| !p.is_empty()).collect();
    let choice = |p: &str| {
        let b = p.as_bytes();
        b.len() > 4 && b[0] == b'[' && b[1].is_ascii_digit() && b[2] == b']' && b[3] == b' '
    };
    parts.len() >= 2 && parts.iter().all(|p| choice(p)) && parts.iter().any(|p| p.starts_with("[0]"))
}

/// agy's input box for the shared finder: always ruled. Up to 1.5.27 the
/// empty box is the bare mark; 1.5.32 draws a placeholder in it after the
/// mark ("Auto mode: … (shift+tab to cycle)", colour 8, faint), and typed
/// text in the default colour. So text in the box is a draft only when a
/// cell of it is not faint, and a read without styles cannot tell
/// (`Unreadable`, as Codex's).
const BOX: composer::Spec = composer::Spec {
    marks: &['>', '!'],
    upper_rule: rule_len,
    lower_rule: rule_len,
    max_rows: usize::MAX,
    echo: no_echo,
    unruled: None,
    placeholder: composer::Placeholder::Faint,
};

fn no_echo(_: &Row) -> bool {
    false
}

/// The hint agy puts after a queued message (1.5.18).
const QUEUED_HINT: &str = "(alt+m to send immediately)";
/// The row agy shows under a message after alt+m, until the turn takes it.
const SENDING: &str = "⎿  Sending to agent...";

/// The mark agy ends a held message's row with when it shows only its
/// start (1.6.4): the row cut to the pane's width (by cells; with the hint
/// after it on the group's last row), and after a message's first line
/// when it has more.
const CUT_MARK: &str = "...";

/// The messages agy holds while it works (observed 1.5.18, 1.6.4): right
/// above the input box (blank rows between, none from 1.6.4), one `▸ ` row
/// each, the rows of one group next to each other. A queued one goes after
/// the turn; the group's last row ends with "(alt+m to send immediately)".
/// After alt+m the hint is gone and "⎿  Sending to agent..." follows the
/// last row: every held message goes, as one user message with their texts
/// on separate lines, at the turn's next opening. A message never takes
/// more than its row: a longer one, or one of several lines, is cut
/// ([`CUT_MARK`]; `Queued::cut`). A group with neither mark is not agy's
/// queue (nothing else on its screen is known to carry them).
///
/// agy holds a typed message only inside a turn: while the group is drawn
/// a turn runs (its spinner row above the group, the footer's left part
/// "Press up to edit queued messages"), also while a multiplexer reports
/// the agent done (1.6.4, a background command with scheduled checks).
pub fn queue(s: &Screen) -> Vec<Queued> {
    if keys(s).is_some() {
        return Vec::new();
    }
    let Ok((upper, _)) = input_box(s) else { return Vec::new() };
    // Up from the box over blank rows, then the group: `▸` rows and the
    // "Sending" row, next to each other. A blank row or anything else (the
    // spinner, a tip, the transcript) ends it.
    let mut last = upper;
    while last > 0 && s.text(last - 1).trim().is_empty() {
        last -= 1;
    }
    let mut first = last;
    while first > 0 {
        let t = s.text(first - 1);
        if t.starts_with("▸ ") || (t.trim() == SENDING && first == last) {
            first -= 1;
        } else {
            break;
        }
    }
    let mut out: Vec<Queued> = Vec::new();
    // The group's mark: the hint on its last message row, or "Sending".
    let mut hinted = false;
    let mut sending = false;
    for i in first..last {
        let t = s.text(i);
        if let Some(rest) = t.strip_prefix("▸ ") {
            let rest = rest.trim_end();
            hinted = rest.ends_with(QUEUED_HINT);
            let text = rest.strip_suffix(QUEUED_HINT).unwrap_or(rest).trim().to_owned();
            let cut = text.strip_suffix(CUT_MARK).map(|s| s.trim_end().to_owned());
            out.push(Queued { text, delivery: Delivery::Queued, cut });
        } else if t.trim() == SENDING {
            sending = true;
            break;
        }
    }
    if sending {
        // alt+m sends every held message, as one (observed with two).
        for q in out.iter_mut() {
            q.delivery = Delivery::Steer;
        }
    } else if !hinted {
        return Vec::new();
    }
    out
}

/// The settings the input box's footer shows ([`box_footer`]) at its right:
/// "[mode · ]model[ · effort]". The effort part is a model's adjustable
/// effort (`Gemini 4 Neon · high`, 1.5.26); a gateway model id's
/// `:low`/`:medium`/`:high` suffix is part of the model (agy keeps the id
/// whole and says its effort "isn't adjustable"), so it is not an effort.
/// No footer (a custom `statusLine` only): nothing, so the record's value
/// stands.
pub fn status_line(s: &Screen, known: &Known) -> Vec<(SettingCategory, String)> {
    // Only under the input box (dialogs and pickers draw the same footer,
    // but the box is what proves the row is the footer).
    if !matches!(read(s), ScreenState::Input { .. }) {
        return Vec::new();
    }
    let Ok((_, lower)) = input_box(s) else { return Vec::new() };
    let Some(right) = box_footer(s, lower) else { return Vec::new() };
    if right == "? for shortcuts" || right == "esc to cancel" {
        return Vec::new();
    }
    // "· 1 task(s) · /tasks" follows while background tasks run.
    let mut parts: Vec<&str> = right.split(" · ").map(str::trim).filter(|p| !p.ends_with("task(s)") && !p.ends_with("tasks") && !p.starts_with('/')).collect();
    let effort = if parts.len() >= 2 && parts.last().is_some_and(|e| known.is_effort(e)) { parts.pop() } else { None };
    let mut out = Vec::new();
    match parts.as_slice() {
        [model] => out.push((SettingCategory::Model, (*model).to_owned())),
        [mode, model] => {
            out.push((SettingCategory::Mode, (*mode).to_owned()));
            out.push((SettingCategory::Model, (*model).to_owned()));
        }
        _ => return Vec::new(),
    }
    if let Some(e) = effort {
        out.push((SettingCategory::Effort, e.to_owned()));
    }
    out
}

/// A question's write-in entry (observed 1.5.25): under the
/// options "Your answer:", the text typed (rows indented by two, room for
/// four), then the hint "enter Submit · esc Back" ("enter Submit All · esc
/// Back" on the last of several questions) at `h` ([`Keys::Entry`]).
/// Returns (the "Your answer:" row, the text).
fn write_in_entry(s: &Screen, h: usize) -> Option<(usize, String)> {
    let top = (h.saturating_sub(12)..h).rev().find(|i| s.text(*i).trim() == "Your answer:")?;
    let typed: Vec<&str> = (top + 1..h).map(|i| s.text(i).trim()).filter(|x| !x.is_empty()).collect();
    Some((top, typed.join(" ")))
}

/// A question option's mark (1.5.25): "[ ] label" / "[x] label" on a
/// question that takes several choices, "✓ label" on the choice made
/// before (shown when the user comes back to the question). Returns (a
/// tick: `Some(on)`, chosen, the label without the mark).
fn option_mark(label: &str) -> (Option<bool>, bool, &str) {
    if let Some(r) = label.strip_prefix("[ ] ") {
        (Some(false), false, r)
    } else if let Some(r) = label.strip_prefix("[x] ").or_else(|| label.strip_prefix("[✓] ")) {
        (Some(true), false, r)
    } else if let Some(r) = label.strip_prefix("✓ ") {
        (None, true, r)
    } else {
        (None, false, label)
    }
}

/// A dialog whose key hint row is at `h` (or, `entry`: a question's
/// write-in entry, whose "Your answer:" row is at `h`): numbered options
/// above it, the question above them, the title above a full-width rule
/// above that.
fn dialog(s: &Screen, h: usize, hint_text: &str, entry: Option<String>) -> ScreenState {
    // Options, bottom up; rows at column 0 between options continue the
    // option above them (a label with line breaks).
    let mut r = h;
    while r > 0 && s.rows[r - 1].is_blank() {
        r -= 1;
    }
    let bottom = r;
    let mut top = None;
    let mut i = bottom;
    while i > 0 {
        i -= 1;
        let t = s.text(i);
        if option_row(t).is_some() {
            top = Some(i);
            continue;
        }
        if t.trim().is_empty() || t.starts_with(' ') {
            break;
        }
        // A continuation row (column 0) of the option above.
    }
    let Some(top) = top else { return ScreenState::Unknown { why: "dialog_without_options" } };
    let mut options: Vec<(bool, Option<u32>, String)> = Vec::new();
    for i in top..bottom {
        let t = s.text(i);
        match option_row(t) {
            Some(o) => options.push(o),
            None => {
                if let Some(last) = options.last_mut() {
                    last.2.push('\n');
                    last.2.push_str(t.trim_end());
                }
            }
        }
    }
    // The question: the nearest non-blank row above the options (agy draws
    // "shift+tab to auto-approve file edits" between them for an edit).
    let q = (0..top).rev().find(|i| !s.rows[*i].is_blank());
    let Some(q) = q else { return ScreenState::Unknown { why: "dialog_without_question" } };
    let question = s.text(q).trim().to_owned();
    let rule = (0..q).rev().take(60).find(|i| rule_len(s.text(*i)).is_some());
    let Some(rule) = rule else { return ScreenState::Unknown { why: "dialog_without_title" } };
    let title = (0..rule).rev().find(|i| !s.rows[*i].is_blank()).map(|i| s.text(i).trim().to_owned()).unwrap_or_default();
    let body: Vec<String> = (rule + 1..q).map(|i| s.text(i).trim().to_owned()).filter(|t| !t.is_empty() && !t.starts_with("shift+tab")).collect();
    let (kind, subject, progress, q_text) = if let Some(rest) = question.strip_prefix("Question ") {
        let (prog, text) = rest.split_once(": ").unwrap_or((rest, ""));
        (DialogKind::Question, Vec::new(), Some(prog.to_owned()), text.to_owned())
    } else if title == "Command" {
        // "Requesting permission for:" then the command's lines.
        let cmd: Vec<&str> = body.iter().skip_while(|t| t.ends_with(':')).map(String::as_str).collect();
        (DialogKind::Permission, vec![format!("$ {}", cmd.join(" "))], None, question.clone())
    } else {
        // A file dialog: the path row ("<path>  +1 -1") first, its diff below.
        let path = body.first().map(|t| split_columns(t).0).unwrap_or_default();
        (DialogKind::Permission, if path.is_empty() { Vec::new() } else { vec![format!("Destination: {path}")] }, None, question.clone())
    };
    let selected = options.iter().position(|o| o.0);
    let answer_in_terminal = selected.is_none().then_some("selection_unreadable");
    // A question is a form ([`ask`]): "Question k/N" (1/1 for one), each
    // option's mark, the write-in row last (agy always adds it).
    let form = (kind == DialogKind::Question).then(|| {
        let (k, n) = progress
            .as_deref()
            .and_then(|p| p.split_once('/'))
            .and_then(|(a, b)| Some((a.trim().parse::<usize>().ok()?, b.trim().parse::<usize>().ok()?)))
            .unwrap_or((1, 1));
        let mut f = ask::Form::new(ask::FormAgent::Agy, Some(ask::Place::Question(k.saturating_sub(1))), n, options.len());
        for (i, (_, _, l)) in options.iter().enumerate() {
            let (tick, chosen, rest) = option_mark(l);
            f.multi |= tick.is_some();
            f.marks[i] = tick.unwrap_or(chosen);
            if i + 1 == options.len() && !rest.starts_with("Write-in") {
                f.texts[i] = Some(rest.to_owned());
            }
        }
        f.write_in = options.len().checked_sub(1);
        f.entry = entry.clone();
        // Enter sends on the last of several questions ("Submit All") and
        // on a single one ("Select", "Submit").
        f.sends = hint_text.contains("Submit All") || (n == 1 && (hint_text.contains("enter Select") || hint_text.contains("enter Submit")));
        f
    });
    let last = options.len().saturating_sub(1);
    ScreenState::Dialog {
        dialog: Dialog {
            requester: None,
            kind,
            title,
            question: Some(q_text).filter(|x| !x.is_empty()),
            subject,
            options: options
                .iter()
                .enumerate()
                .map(|(i, (_, d, l))| {
                    let (label, takes_text) = if form.is_some() { (option_mark(l).2.to_owned(), i == last) } else { (l.clone(), l.starts_with("Write-in")) };
                    ShownOption { label, digit: *d, key: None, description: None, takes_text, ends_agent: false, ..Default::default() }
                })
                .collect(),
            selected,
            chosen: None,
            on_submit: false,
            confirm: Confirm::Enter,
            horizontal: false,
            // Not observed for every dialog (the docs: Esc denies a file
            // creation, does not dismiss an edit; the footer says "esc to
            // cancel"): never offered.
            esc: EscMeaning::Unknown,
            progress,
            answer_in_terminal,
            opens_with: None,
            input_below: None,
            pages: None,
            form,
            ends: None,
        },
    }
}

/// The folder trust dialog: "Accessing workspace:", the folder, "Do you
/// trust the contents of this project?", "> Yes, I trust this folder" /
/// "No, exit" above `↑/↓ Navigate · enter Confirm`. "No, exit" ends agy:
/// never offered or pressed in a session, the decline at launch; "Yes, …"
/// is kept for later launches.
fn trust(s: &Screen, h: usize) -> ScreenState {
    use yahui_protocol::agent::OptionKind;
    let mut opts: Vec<(bool, String)> = Vec::new();
    let mut r = h;
    while r > 0 {
        r -= 1;
        let t = s.text(r);
        if t.trim().is_empty() {
            if opts.is_empty() {
                continue;
            }
            break;
        }
        match (t.strip_prefix("> "), t.strip_prefix("  ")) {
            (Some(x), _) => opts.push((true, x.trim().to_owned())),
            (None, Some(x)) => opts.push((false, x.trim().to_owned())),
            _ => break,
        }
    }
    opts.reverse();
    let head: Vec<String> = (r.saturating_sub(12)..r).map(|i| s.text(i).trim().to_owned()).filter(|x| !x.is_empty()).collect();
    let Some(question) = head.iter().find(|t| t.contains("trust")).cloned() else {
        return ScreenState::Unknown { why: "trust_dialog_unreadable" };
    };
    if opts.len() < 2 {
        return ScreenState::Unknown { why: "trust_dialog_unreadable" };
    }
    let folder = head.iter().position(|t| t.starts_with("Accessing workspace")).and_then(|i| head.get(i + 1)).cloned();
    let selected = opts.iter().position(|o| o.0);
    ScreenState::Dialog {
        dialog: Dialog {
            requester: None,
            kind: DialogKind::Trust,
            title: head.first().cloned().unwrap_or_default(),
            question: Some(question),
            subject: folder.map(|f| vec![format!("Folder: {f}")]).unwrap_or_default(),
            options: opts
                .iter()
                .map(|(_, l)| {
                    let lower = l.to_ascii_lowercase();
                    let exit = lower.contains("exit");
                    let kind = if exit {
                        OptionKind::Decline
                    } else if lower.starts_with("yes") {
                        OptionKind::AllowAlways
                    } else {
                        OptionKind::Other
                    };
                    ShownOption { label: l.clone(), ends_agent: exit, kind: Some(kind), ..Default::default() }
                })
                .collect(),
            answer_in_terminal: selected.is_none().then_some("selection_unreadable"),
            opens_with: None,
            input_below: None,
            pages: None,
            form: None,
            ends: None,
            selected,
            chosen: None,
            on_submit: false,
            confirm: Confirm::Enter,
            horizontal: false,
            esc: EscMeaning::Unknown,
            progress: None,
        },
    }
}

/// agy's screens while it starts (1.5.25, observed in test sessions;
/// written-down shapes in `tests/fixtures/screens/agy/launch-*`):
///
/// | Screen | Read as |
/// | --- | --- |
/// | folder trust ("Accessing workspace:", `enter Confirm`) | `trust`; "No, exit" is the decline |
/// | "You are currently not signed in", "Select login method" | `signed_out` |
/// | the colour scheme with "[Next]" under it; terms and data use with "[Previous]" and "[Done]" | `first_run_setup` |
/// | the input box | ready |
pub fn launch(s: &Screen) -> crate::launch::LaunchScreen {
    use crate::launch::{self as l, LaunchScreen};
    use yahui_protocol::agent::{LaunchReason, RequestKind};
    if s.last_nonblank().is_none() {
        return LaunchScreen::Unknown { why: "empty_screen", detail: None };
    }
    // First-run setup (1.5.25): a page with a button row of only "[Next]"
    // (the colour scheme) or "[Previous]" and "[Done]" (terms and data use),
    // no input box; its key hints and the model on rows of their own.
    let buttons = (0..s.rows.len()).any(|i| {
        let words: Vec<&str> = s.text(i).split_whitespace().collect();
        words == ["[Next]"] || words == ["[Previous]", "[Done]"]
    });
    if buttons && input_box(s).is_err() {
        return LaunchScreen::NeedsTerminal { reason: LaunchReason::FirstRunSetup, detail: None };
    }
    if let Some((h, Keys::Hint(text))) = keys(s) {
        if text.contains("enter Confirm") {
            let ScreenState::Dialog { dialog } = trust(s, h) else {
                return LaunchScreen::Unknown { why: "trust_dialog_unreadable", detail: l::prominent_line(s) };
            };
            // The text between the folder and the options.
            let opts_top = (0..h).rev().take_while(|i| s.rows[*i].is_blank() || s.text(*i).starts_with("> ") || s.text(*i).starts_with("  ")).last().unwrap_or(h);
            let title = (opts_top.saturating_sub(14)..opts_top).find(|i| s.text(*i).trim().starts_with("Accessing workspace"));
            let message = title.map(|t| l::paragraphs(s, t, opts_top)).and_then(|p| p.get(2..).map(|m| m.join("\n\n")));
            return l::ask(RequestKind::Trust, dialog, message, None);
        }
    }
    // The sign-in page: its rows anywhere on the live screen.
    let live = live_from(s);
    let find = |f: &dyn Fn(&str) -> bool| s.lowest_from(live, |i| f(s.text(i).trim())).map(|i| s.text(i).trim().to_owned());
    let signed_out = find(&|t| t.contains("not signed in"));
    let login = find(&|t| t.starts_with("Select login method"));
    if signed_out.is_some() || login.is_some() {
        let detail = signed_out.or(login);
        return LaunchScreen::NeedsTerminal { reason: LaunchReason::SignedOut, detail: detail.and_then(|d| l::clip(&d)) };
    }
    l::from_reader(s, read(s))
}

/// The keys that answer question `k` of agy's question form (shown now as
/// `d`) with `wants[k]` ([`ask`]; observed with 1.5.25,
/// one to three questions):
///
/// - ↑/↓ move the cursor; on a question that takes one choice Enter
///   chooses the option under it and shows the next question (on the last
///   one, or a single one, it sends every answer: "enter Submit All");
/// - on a question that takes several choices Space ticks the option under
///   the cursor ("[x]") and Enter on an option moves on (sends on the last);
/// - Enter on "Write-in..." (always the last row) opens the entry ("Your
///   answer:"); a paste goes into it; Enter there commits the text and
///   moves on (sends on the last). With ticks the answer is the ticked
///   labels and the text.
///
/// Answers are held until the last Enter sends them. Going back to a
/// question shows its choice as "✓ label" (or "✓ text" in the write-in
/// row): what Enter on another option then does was not observed, so a
/// question that holds another choice or any written text is left to the
/// terminal.
pub(crate) fn plan(k: usize, qs: &[Question], wants: &[ask::Want], d: &Dialog, f: &ask::Form) -> Result<Vec<ask::Step>, (NotSentReason, &'static str)> {
    use ask::{Place, Step, Then};
    let at = Place::Question(k);
    let (q, want) = (&qs[k], &wants[k]);
    let n = q.options.len();
    let Some(w) = f.write_in.filter(|w| *w == n) else {
        return Err((NotSentReason::AnswerInTerminal, "the question's write-in row is not where Yahui expects it; answer in the terminal"));
    };
    if f.entry.is_some() || f.texts.iter().any(Option::is_some) {
        return Err((NotSentReason::AnswerInTerminal, "the question already holds a written answer; finish in the terminal"));
    }
    let mut steps = Vec::new();
    if f.multi {
        steps.extend(ask::reconcile(at, f, (0..n).map(|r| (r, want.choices.contains(&r))), "space"));
    } else if let Some(p) = f.marks.iter().position(|m| *m) {
        if want.text.is_some() || want.choices.first() != Some(&p) {
            return Err((NotSentReason::AnswerInTerminal, "the question already holds another answer; finish in the terminal"));
        }
    }
    match (&want.text, want.choices.first()) {
        (Some(t), _) => {
            steps.push(Step::Cursor { at, row: w });
            steps.push(Step::Key { at, key: "enter", then: Then::EntryOpen });
            steps.push(Step::Type { at, text: t.clone(), then: Then::Entry(t.clone()) });
        }
        (None, Some(i)) if !f.multi => steps.push(Step::Cursor { at, row: *i }),
        (None, _) => {
            // Enter on an option row moves on; on the write-in row it would
            // open the entry.
            let last = steps.iter().rev().find_map(|s| match s {
                Step::Cursor { row, .. } => Some(*row),
                _ => None,
            });
            let row = last.or(d.selected).filter(|r| *r != w).unwrap_or(0);
            steps.push(Step::Cursor { at, row });
        }
    }
    steps.push(if k + 1 == qs.len() { Step::Send { at, key: "enter" } } else { Step::Key { at, key: "enter", then: Then::Arrive(Place::Question(k + 1)) } });
    Ok(steps)
}
