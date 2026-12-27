//! Claude Code's screen (written against Claude Code 2.1.332;
//! constructed-equivalent captures in `tests/fixtures/screens/claude/`).
//!
//! Claude draws its input box between two full-width `─` rules, the prompt
//! row starting with `❯`, the footer below (the mode row, and as the
//! session goes a status line and the list of background agents, so it has
//! no fixed height); the slash menu is drawn above the box. A dialog
//! replaces the box: it starts at a full-width `─` rule (pickers and the
//! plan approval at a `▔` row) and ends with its key hint row, the lowest
//! on the screen (what is drawn under it, such as the list of background
//! agents, is not read; with the input box drawn there is no dialog):
//!
//! | Dialog | Key hint row (2.1.332) | From 2.1.341 (observed on 2.1.346) |
//! | --- | --- | --- |
//! | tool permission (Bash, Edit, …) | `Esc to cancel · Tab to amend` | `tab to amend · esc to cancel` |
//! | tool permission (WebFetch) | not observed | `enter to confirm · esc to cancel`, under "Do you want to allow Claude to fetch this content?" ([`asks_permission`]) |
//! | AskUserQuestion | `Enter to select · ↑/↓ to navigate · Esc to cancel` (several questions: `Tab/Arrow keys`; a narrow pane wraps it over two rows) | `↑/↓ to navigate · ←/→ to switch · enter to select · esc to cancel` ([`key_hints`], [`ask_form`]) |
//! | plan approval (ExitPlanMode) | `ctrl+g to edit in … · <plan file>` under "Would you like to proceed?" | the same, then ` · esc to cancel` |
//! | folder trust | `Enter to confirm · Esc to cancel` | `enter to confirm · esc to cancel` |
//! | usage-limit menu ("What do you want to do?") | `Enter to confirm · Esc to cancel` | not observed |
//! | cached-context confirmation ("Switch model?") | `Enter to confirm · Esc to cancel` | `enter to confirm · esc to cancel` |
//! | pickers (`/model`, `/effort`) | `… Enter to save · Esc to cancel` | `… enter to save · esc to cancel` |
//! | panels (`/status`, `/config`, `/resume`, …) | `… Esc to close`, `… Esc to go back` | `… esc to close`, `… esc to go back` |
//!
//! 2.1.341 wrote every hint row in lower case with `esc to …` last; the
//! words are compared without case ([`hint_of`]), so one set of rules
//! reads both versions.
//!
//! Options are numbered (`❯ 1. Yes`), the cursor is `❯`; the folder trust
//! dialog's options have no numbers. Nothing above the dialog's block is
//! read, so the transcript's `❯` prompts and `⎿` results never match.
//!
//! The usage-limit menu (observed once) shares the folder trust's
//! hint row and is told apart by its shape ([`limit_menu`]): a full-width
//! `▔` rule, the question right under it ("What do you want to do?",
//! bold), numbered options (stop and wait, wait and continue at the reset
//! time, usage credits, upgrade; the set is the account's). It reads as a
//! question answered with arrows and Enter. Offering, or highlighting, the
//! option that continues later says nothing about a continue scheduled:
//! the read sets no limit state. A wrapped label (a narrow pane) continues
//! under its label (inferred).
//!
//! AskUserQuestion is read as a form ([`Dialog::pages`], observed, the
//! shapes in [`super::pages`]): one single-choice question
//! under " ☐ Fruit"; several questions, or one that takes several choices,
//! on tabs (`←  ☐ Output  ☐ Levels  ✔ Submit  →`, ☒ once answered) with a
//! last tab ("Review your answers": each question `● …` with its answer
//! `→ …` above "Submit answers" and "Cancel", and no hint row: it is
//! recognised by that shape, the lowest on the screen). A several-choices
//! question's options are `[ ] Label` / `[✔] Label` (the ticks), with a row
//! "Next" or "Submit" under them; a single choice made earlier shows as
//! `Label ✔`; the row before the rule is the write-in row ("Type
//! something." faint while empty, else the text typed), "Chat about this"
//! after the rule ends the form. Such a form is answered with every
//! question at once ([`super::pages::FormWalk`]).
//!
//! From 2.1.341 (observed on 2.1.346; `tests/fixtures/screens/claude/
//! ask346-*`) the form is drawn differently and read into the same
//! [`Pages`]: the header is "Ask · Fruit" for one question, one that takes
//! several choices included (no tabs: Enter on its choice or on its
//! "Submit" row sends it), or tabs "Ask  Day ✔   Food   Submit" for
//! several ([`ask_header`]); everything is indented by two columns; the
//! write-in row reads "Type something else" and is the last option;
//! there is no "Chat about this"; the review ("Submit" tab) lists
//! "<tab>: <answer>" per question, "Not answered" for none
//! ([`ask_review`]), and has a hint row. The hint row
//! names the keys for the row under the cursor and loses its first parts
//! in a narrow pane ([`key_hints`]); the form is told by its "Ask" header.

use super::*;
use super::composer;
use unicode_width::UnicodeWidthStr;
use yahui_protocol::agent::Delivery;

/// A full-width rule of `ch` (at least 20 of them from column 0, nothing
/// else on the row).
fn rule(t: &str, ch: char) -> bool {
    let n = t.chars().count();
    if n >= 20 && t.chars().all(|c| c == ch) {
        return true;
    }
    // The input box's upper rule carries the session's name once it has
    // one ("──── … ──── create-hello-file ─", 2.1.332).
    ch == '─' && t.starts_with("────") && t.ends_with('─') && t.chars().filter(|c| *c == '─').count() >= 20
}

/// A `─` rule, possibly indented (the plan dialog's inner rule).
fn inner_rule(t: &str) -> bool {
    let r = t.trim_start();
    r.chars().count() >= 20 && r.chars().all(|c| c == '─')
}

/// A numbered option row: `❯ 1. label` / `  2. label`. Returns (selected,
/// digit, label column, label).
fn option_row(t: &str) -> Option<(bool, u32, usize, String)> {
    let lead = t.chars().take_while(|c| *c == ' ').count();
    if lead > 6 {
        return None;
    }
    let r = &t[lead..];
    let (sel, r2) = match r.strip_prefix('❯') {
        Some(rest) => (true, rest.trim_start()),
        None => (false, r),
    };
    let dot = r2.find(". ")?;
    let n: u32 = r2[..dot].parse().ok()?;
    let after = &r2[dot + 1..];
    let label = after.trim_start();
    let col = t.chars().count() - label.chars().count();
    Some((sel, n, col, label.trim_end().to_owned()))
}

/// "Next" / "Submit" under a several-choices question's options, possibly
/// with the cursor on it ("❯    Next"): (the cursor is on it, the name).
fn next_row_of(t: &str) -> Option<(bool, &str)> {
    let tt = t.trim();
    let bare = tt.strip_prefix('❯').map_or(tt, str::trim_start);
    matches!(bare, "Next" | "Submit").then_some((tt.starts_with('❯'), bare))
}

/// The hint row a dialog or picker ends with, and what it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hint {
    Permission,
    Question,
    Questions,
    Plan,
    /// "Enter to confirm · Esc to cancel": the folder trust, the
    /// usage-limit menu, or a cached-context confirmation.
    Confirm,
    Picker,
}

/// The review tab of a question form, which has no hint row (2.1.332):
/// numbered options ("Submit answers", "Cancel"), above them "Review your
/// answers" under a header of tabs under a full-width rule; the lowest such
/// block on the screen, with no input box drawn. The row after the
/// options, as if it were the hint.
fn review_end(s: &Screen) -> Option<usize> {
    if input_box(s).is_some() {
        return None;
    }
    let last = s.lowest_from(0, |i| review_at(s, i).is_some())?;
    review_at(s, last)
}

/// [`review_end`] for the options block whose last row is `last`.
fn review_at(s: &Screen, last: usize) -> Option<usize> {
    option_row(s.text(last))?;
    if option_row(s.text(last + 1)).is_some() {
        return None;
    }
    let mut r = last;
    while r > 0 && option_row(s.text(r - 1)).is_some() {
        r -= 1;
    }
    let title = (r.saturating_sub(30)..r).rev().find(|i| s.text(*i).trim() == "Review your answers")?;
    let header = (title.saturating_sub(3)..title).rev().find(|i| !s.rows[*i].is_blank())?;
    tabs(s.text(header))?;
    let top = (0..header).rev().find(|i| !s.rows[*i].is_blank())?;
    rule(s.text(top), '─').then_some(last + 1)
}

/// The key hint row a dialog or picker ends with: the lowest on the
/// screen, whatever is drawn under it (a question form can have the input
/// box's named upper rule drawn under its hint row, 2.1.332 in a taller
/// pane). A dialog replaces the input box: with the box drawn, there is
/// none (a hint row above the box is the transcript's).
fn hint(s: &Screen) -> Option<(usize, Hint)> {
    if input_box(s).is_some() {
        return None;
    }
    // A pane narrower than the hint row wraps it at a word onto the rows
    // under it (2.1.332: "… · Esc" / "to cancel" at 50 columns; 2.1.346: a
    // question's write-in row over three rows at 28 columns): the row and
    // up to two non-blank rows under it read together; the first is where
    // the dialog ends.
    let at = |i: usize| {
        let mut t = String::new();
        for n in (i..s.rows.len()).take(3) {
            if s.rows[n].is_blank() {
                return None;
            }
            if n > i {
                t.push(' ');
            }
            t.push_str(s.text(n).trim());
            if let Some(h) = hint_of(s, i, &t) {
                return Some(h);
            }
        }
        None
    };
    let i = s.lowest_from(0, |i| at(i).is_some())?;
    Some((i, at(i)?))
}

/// What the hint row `t` (at row `last`) is. Its words are compared
/// without case: 2.1.341 wrote the same hints in lower case ("tab to amend
/// · esc to cancel", "enter to confirm · esc to cancel", "esc to close").
/// Two rows only 2.1.332 draws are matched as it wrote them: the question
/// form's ("Enter to select · …"; 2.1.341's form is told by its "Ask"
/// header, [`ask_form`]) and a permission's "Esc to cancel" first (2.1.341
/// puts `esc to …` last).
fn hint_of(s: &Screen, last: usize, t: &str) -> Option<Hint> {
    let l = t.to_lowercase();
    Some(if l.contains("enter to save") || l.contains("to adjust") || l.contains("esc to close") || l.contains("esc to go back") {
        Hint::Picker
    } else if l.contains("tab to amend") || (t.starts_with("Esc to cancel") && t.len() < 40) {
        Hint::Permission
    } else if t.contains("Enter to select") && t.contains("Tab/Arrow keys") {
        Hint::Questions
    } else if t.contains("Enter to select") && t.contains("to navigate") {
        Hint::Question
    } else if key_hints(t) && ask_form(s, last) {
        Hint::Question
    } else if l.starts_with("enter to confirm") && l.contains("esc to cancel") {
        if asks_permission(s, last) {
            Hint::Permission
        } else {
            Hint::Confirm
        }
    } else if l.starts_with("ctrl+g to edit") && (last.saturating_sub(8)..last).any(|i| s.text(i).contains("Would you like to proceed?")) {
        Hint::Plan
    } else {
        return None;
    })
}

/// Whether the dialog that ends at row `last` asks for a tool's
/// permission: a row under its top rule (the nearest full-width `─` or `▔`
/// rule above) starts with "Do you want" (2.1.346's WebFetch: "Do you want
/// to allow Claude to fetch this content?" over "enter to confirm · esc to
/// cancel"). The folder trust, the cached-context confirmations and the
/// usage-limit menu share that hint row and ask nothing of the kind.
fn asks_permission(s: &Screen, last: usize) -> bool {
    let Some(top) = (last.saturating_sub(40)..last).rev().find(|i| rule(s.text(*i), '─') || rule(s.text(*i), '▔')) else { return false };
    (top + 1..last).any(|i| s.text(i).trim_start().starts_with("Do you want"))
}

/// A hint row of Claude Code 2.1.341 on: keys and what they do, `·`
/// between them, the last "esc to cancel" ("↑/↓ to navigate · ←/→ to
/// switch · enter to select · esc to cancel"). Its parts change with the
/// row under the cursor ("space to toggle", "enter to submit · ctrl+g to
/// edit in Vim", "enter to confirm"), and a narrower pane leaves the first
/// ones out, down to "esc to cancel" alone, or wraps the row at a word.
fn key_hints(t: &str) -> bool {
    let parts: Vec<&str> = t.split(" · ").collect();
    parts.last().is_some_and(|l| l.eq_ignore_ascii_case("esc to cancel"))
        && parts.iter().all(|p| p.split_once(" to ").is_some_and(|(key, what)| !key.is_empty() && !key.contains(' ') && !what.is_empty()))
}

/// Whether the dialog that ends at row `last` is a question form of Claude
/// Code 2.1.341 on: the nearest full-width `─` rule above it has "Ask" right
/// under it ([`ask_header`]).
fn ask_form(s: &Screen, last: usize) -> bool {
    let Some(top) = (last.saturating_sub(40)..last).rev().find(|i| rule(s.text(*i), '─')) else { return false };
    let t = s.text(top + 1).trim();
    t == "Ask" || t.starts_with("Ask · ") || t.starts_with("Ask  ")
}

/// Claude Code's screen reader.
pub fn read(s: &Screen) -> ScreenState {
    // The lowest of a key hint row and a review tab's end.
    let end = match (hint(s), review_end(s)) {
        (Some((h, kind)), Some(r)) if r <= h => Some((h, kind)),
        (_, Some(r)) => Some((r, Hint::Questions)),
        (h, None) => h,
    };
    if let Some((h, kind)) = end {
        if kind == Hint::Picker {
            return ScreenState::Menu { menu: MenuKind::Picker, dismiss: None };
        }
        return match dialog(s, h, kind) {
            ScreenState::Dialog { mut dialog } => {
                dialog.ends = auto_continue(s, h);
                ScreenState::Dialog { dialog }
            }
            st => st,
        };
    }
    input(s)
}

/// The countdown a question form shows under its hint row `h` for its last
/// seconds when `askUserQuestionTimeout` is set (2.1.332, observed:
/// "auto-continue in 5s · any key to stay", right-aligned): the form then
/// closes without an answer, so no option is taken.
fn auto_continue(s: &Screen, h: usize) -> Option<super::Ends> {
    (h + 1..(h + 3).min(s.rows.len())).find_map(|i| {
        let t = s.text(i).trim();
        let (left, _) = t.strip_prefix("auto-continue in ")?.split_once(" · ")?;
        Some(super::Ends { in_secs: super::countdown_secs(left)?, with: None })
    })
}

/// One option as read: (selected, digit, label, description rows).
struct Opt {
    sel: bool,
    digit: Option<u32>,
    label: String,
    desc: Vec<String>,
    /// Its row and the label's column.
    row: usize,
    col: usize,
    /// A rule comes right before it (question forms: "Chat about this").
    after_rule: bool,
}

fn dialog(s: &Screen, h: usize, kind: Hint) -> ScreenState {
    if kind == Hint::Confirm {
        return match limit_menu(s, h).or_else(|| switch_confirm(s, h)) {
            Some(dialog) => ScreenState::Dialog { dialog },
            None => trust(s, h),
        };
    }
    // The options: numbered rows above the hint, with their continuation
    // rows (deeper than the label column) and rules between them (the
    // question's "Chat about this" row comes after a rule).
    let mut i = h;
    let mut rows: Vec<(usize, String)> = Vec::new();
    let mut first_opt = None;
    while i > 0 {
        i -= 1;
        let t = s.text(i);
        if let Some((_, _, _, _)) = option_row(t) {
            first_opt = Some(i);
        } else if rule(t, '─') {
            // A rule between options (questions: before "Chat about this")
            // has an option right below it; the dialog's top rule does not.
            if option_row(s.text(i + 1)).is_none() {
                break;
            }
        } else if first_opt.is_some() && next_row_of(t).is_none() && (t.trim().is_empty() || !t.starts_with(' ')) {
            break;
        }
        rows.push((i, t.to_owned()));
        if h - i > 40 {
            break;
        }
    }
    let Some(o0) = first_opt else { return ScreenState::Unknown { why: "dialog_without_options" } };
    let mut opts: Vec<Opt> = Vec::new();
    let mut col = 0usize;
    let mut on_submit = false;
    let mut next_row: Option<String> = None;
    let mut ruled = false;
    for r in o0..h {
        let t = s.text(r);
        if inner_rule(t) || rule(t, '─') {
            ruled = true;
            continue;
        }
        if t.trim().is_empty() {
            continue;
        }
        if let Some((sel, n, c, label)) = option_row(t) {
            col = c;
            opts.push(Opt { sel, digit: Some(n), label, desc: Vec::new(), row: r, col: c, after_rule: ruled });
            ruled = false;
            continue;
        }
        let lead = t.chars().take_while(|c| *c == ' ').count();
        if let Some((on, name)) = next_row_of(t) {
            on_submit = on;
            next_row = Some(name.to_owned());
            continue;
        }
        let tt = t.trim();
        if let Some(o) = opts.last_mut() {
            if lead >= col.saturating_sub(1) {
                o.desc.push(tt.to_owned());
                continue;
            }
        }
        // A row of another shape in the option block: a hint ("shift+tab
        // to approve …" sits under an option, deeper).
        if let Some(o) = opts.last_mut() {
            o.desc.push(tt.to_owned());
        }
    }
    if opts.is_empty() || opts.iter().enumerate().any(|(k, o)| o.digit != Some(k as u32 + 1)) {
        return ScreenState::Unknown { why: "options_not_numbered" };
    }
    // The dialog's top: the nearest full-width `─` rule above the options
    // (`▔` for the plan approval).
    let mut top = None;
    for r in (0..o0).rev() {
        let t = s.text(r);
        if rule(t, '─') || rule(t, '▔') || (kind == Hint::Plan && inner_rule(t)) {
            top = Some(r);
            break;
        }
        if o0 - r > 40 {
            break;
        }
    }
    let Some(top) = top else { return ScreenState::Unknown { why: "dialog_without_top" } };
    let head: Vec<String> = (top + 1..o0).map(|r| s.text(r).trim().to_owned()).filter(|t| !t.is_empty()).collect();
    // Several questions on tabs: the header's tabs, and on the review tab
    // its rows.
    let mut pages: Option<Pages> = None;
    let mut chosen: Option<usize> = None;
    let mut requester: Option<String> = None;
    let (dkind, title, question, subject, esc, multi, several) = match kind {
        Hint::Permission => {
            let title = head.first().cloned().unwrap_or_default();
            // A sub-agent's prompt drawn in the main view says who asks after
            // its title: "Bash command · from the general-purpose agent"
            // (2.1.332, observed).
            let title = match title.split_once(" · from the ").and_then(|(t, who)| Some((t, who.strip_suffix(" agent")?))) {
                Some((t, who)) if !who.trim().is_empty() => {
                    requester = Some(who.trim().to_owned());
                    t.trim_end().to_owned()
                }
                _ => title,
            };
            let question = head.iter().rev().find(|t| t.starts_with("Do you want")).cloned();
            // The dashed block holds the command (Bash) or the diff (edits).
            let mut subject = Vec::new();
            let dashed: Vec<usize> = (top + 1..o0).filter(|r| rule(s.text(*r).trim(), '╌')).collect();
            if title.contains("command") {
                if let [a, b, ..] = dashed.as_slice() {
                    // A command drawn with a faint `│ ` gutter (2.1.332, a
                    // command with a safety note): the gutter is not text.
                    let cmd: Vec<String> = (a + 1..*b).map(|r| s.text(r).trim()).filter(|t| !t.is_empty()).map(|t| t.strip_prefix("│ ").unwrap_or(t).to_owned()).collect();
                    if !cmd.is_empty() {
                        subject.push(format!("$ {}", cmd.join(" ")));
                    }
                    // Why it asks ("This command requires approval", "Quoted
                    // text in this command can't be checked before it
                    // runs"): the rows between the closing dashed rule and
                    // the question.
                    let ask = (b + 1..o0).find(|r| s.text(*r).trim().starts_with("Do you want")).unwrap_or(o0);
                    let reason = reason_text(s, b + 1..ask, s.text(top).width());
                    if !reason.is_empty() {
                        subject.push(format!("Reason: {reason}"));
                    }
                }
            } else if let Some(path) = head.get(1).filter(|_| title.contains("file")) {
                subject.push(format!("Destination: {path}"));
            }
            (DialogKind::Permission, title, question, subject, EscMeaning::AbortTurn, false, false)
        }
        Hint::Question | Hint::Questions => {
            // The header names the question(s): "☐ Favourite colour",
            // "←  ☐ Fruit  ✔ Submit  →" (2.1.332), "Ask · Fruit", "Ask  Fruit
            // ✔   Size   Submit" (2.1.341 on; a narrow pane wraps its tabs:
            // the rows down to the first blank one, joined); the question
            // follows it (wrapped over rows: joined). The review tab lists
            // each question with its answer.
            let first = (top + 1..o0).find(|r| !s.rows[*r].is_blank()).unwrap_or(o0);
            let hdr_end = (first..o0).find(|r| s.rows[*r].is_blank()).unwrap_or(o0);
            let header = (first..hdr_end).map(|r| s.text(r).trim()).collect::<Vec<_>>().join("   ");
            let body: Vec<usize> = (hdr_end..o0).filter(|r| !s.rows[*r].is_blank()).collect();
            let marks = header.matches(['☐', '☒', '☑']).count();
            let old = tabs(&header).or_else(|| one_question(&header));
            let ask = old.is_none();
            pages = old.or_else(|| ask_header(&header));
            // 2.1.332's review is titled "Review your answers"; 2.1.341's
            // has a row "<tab>: <answer>" per question.
            let ask_review = pages.as_ref().filter(|p| ask && p.tabs).and_then(|p| ask_review(s, &body, &p.names));
            let review = pages.as_ref().is_some_and(|p| p.tabs) && (ask_review.is_some() || body.first().is_some_and(|r| s.text(*r).trim() == "Review your answers"));
            let question = match &pages {
                Some(_) if review => (!ask).then(|| "Review your answers".to_owned()),
                Some(_) if !body.is_empty() => Some(question_text(&body.iter().map(|r| s.text(*r)).collect::<Vec<_>>())),
                _ => body.first().map(|r| s.text(*r).trim().to_owned()),
            };
            // Ticks ("[ ] Apple", "[✔] Apple") and a single choice made
            // earlier ("Friday ✔") are marks, not part of the label.
            let ticks: Vec<bool> = opts.iter().map(|o| o.label.starts_with("[✔]") || o.label.starts_with("[x]")).collect();
            let multi = opts.iter().any(|o| o.label.starts_with("[ ]") || o.label.starts_with("[✔]") || o.label.starts_with("[x]"));
            for (i, o) in opts.iter_mut().enumerate() {
                if multi {
                    if let Some(rest) = o.label.strip_prefix("[ ]").or_else(|| o.label.strip_prefix("[✔]")).or_else(|| o.label.strip_prefix("[x]")) {
                        let rest = rest.trim_start().to_owned();
                        o.col += o.label.chars().count() - rest.chars().count();
                        o.label = rest;
                    }
                } else if let Some(rest) = o.label.strip_suffix(" ✔") {
                    o.label = rest.trim_end().to_owned();
                    chosen = Some(i);
                }
            }
            if let Some(p) = pages.as_mut() {
                if review {
                    p.on_review = true;
                    if let Some((rows, unanswered)) = ask_review {
                        p.review = rows;
                        p.unanswered = unanswered;
                    } else {
                        p.review = review_rows(s, top + 1, o0);
                        p.unanswered = head.iter().any(|t| t.starts_with('⚠') && t.contains("unanswered"));
                    }
                } else {
                    // "Chat about this" after the rule (2.1.332; 2.1.341
                    // has none); the write-in row is the question's last
                    // option before it.
                    p.declines = opts.iter().position(|o| o.after_rule && o.label.to_ascii_lowercase().starts_with("chat about this"));
                    p.write_in = p.declines.unwrap_or(opts.len()).checked_sub(1);
                    if let Some(w) = p.write_in {
                        let o = &opts[w];
                        let placeholder = matches!(squash(&o.label).as_str(), "Type something." | "Type something" | "Type something else") && o.desc.is_empty();
                        // Styled: the placeholder is dim (gray; faint with
                        // its first cell drawn reversed while the cursor is
                        // on it), typed text is not.
                        let row = &s.rows[o.row];
                        let dim = !row.styled() || dim_from(row, o.col) || dim_from(row, o.col + 1);
                        p.write_in_empty = placeholder && dim;
                    }
                    if multi {
                        p.ticks = ticks;
                        p.next_row = next_row.clone();
                    }
                    p.types_text = p.write_in.is_some();
                }
            }
            (DialogKind::Question, header.trim_matches(['←', '→', ' ']).to_owned(), question, Vec::new(), EscMeaning::AbortTurn, multi, marks > 1)
        }
        Hint::Plan => {
            // "Ready to code?" heads the box above (the `▔` row).
            let title = (0..o0).rev().take(60).map(|r| s.text(r).trim()).find(|t| t.ends_with('?') && t.starts_with("Ready")).unwrap_or("Plan").to_owned();
            let question = head.iter().find(|t| t.contains("Would you like to proceed?")).cloned();
            (DialogKind::PlanApproval, title, question, Vec::new(), EscMeaning::Back, false, false)
        }
        Hint::Confirm | Hint::Picker => unreachable!(),
    };
    let selected = opts.iter().position(|o| o.sel);
    let write_in = pages.as_ref().and_then(|p| p.write_in);
    let options: Vec<ShownOption> = opts
        .iter()
        .enumerate()
        .map(|(i, o)| {
            let lower = o.label.to_ascii_lowercase();
            // A question's write-in row (whatever it shows), "Tell Claude
            // what to change" (plan): they take text. "Chat about this"
            // takes none: it ends the form.
            let takes_text = Some(i) == write_in || (write_in.is_none() && lower.starts_with("type something")) || lower.starts_with("tell claude what to change");
            let (label, desc) = if dkind == DialogKind::Question || dkind == DialogKind::PlanApproval {
                (o.label.clone(), (!o.desc.is_empty()).then(|| o.desc.join(" ")))
            } else {
                // Permission options wrap under themselves.
                (std::iter::once(o.label.as_str()).chain(o.desc.iter().map(String::as_str)).collect::<Vec<_>>().join(" "), None)
            };
            ShownOption { label, digit: o.digit, key: None, description: desc.filter(|d| squash(d) != squash(&o.label)), takes_text, ends_agent: false, ..Default::default() }
        })
        .collect();
    if let Some(p) = pages.as_mut().filter(|p| p.on_review) {
        p.submit = options.iter().position(|o| o.label == "Submit answers");
    }
    // A form is answered together with the record's questions (the source
    // checks them: `pages::offer`); several choices or several questions in
    // another shape, in the terminal.
    let answer_in_terminal = if multi && pages.is_none() {
        Some("multi_select")
    } else if several && pages.is_none() {
        Some("multiple_questions")
    } else if selected.is_none() && !on_submit {
        Some("selection_unreadable")
    } else {
        None
    };
    ScreenState::Dialog {
        dialog: Dialog {
            kind: dkind,
            title,
            requester,
            question,
            subject,
            options,
            selected,
            chosen,
            on_submit,
            confirm: Confirm::Enter,
            horizontal: false,
            esc,
            progress: None,
            answer_in_terminal,
            opens_with: None,
            input_below: None,
            pages,
            form: None,
            ends: None,
        },
    }
}

/// A permission's reason from its rows, one line per line it has: the
/// non-blank rows in order, a row the pane wrapped joined to the one before
/// it with a space. The screen does not say which breaks are the pane's:
/// a row is taken as wrapped when the next row's first word would not have
/// fit after it (Claude leaves one column free on each side of the dialog:
/// at 52 columns "… can't be checked" ends at 45 and "before" moved down),
/// and a row the word would have fit on ends a line of the reason's own.
/// Widths in terminal cells. `width`: the pane's, the dialog's top rule's.
fn reason_text(s: &Screen, rows: std::ops::Range<usize>, width: usize) -> String {
    let mut lines: Vec<String> = Vec::new();
    let mut end: Option<usize> = None;
    for r in rows {
        let raw = s.text(r).trim_end();
        let t = raw.trim_start();
        if t.is_empty() {
            end = None;
            continue;
        }
        let word = t.split(' ').next().unwrap_or("").width();
        match (lines.last_mut(), end) {
            (Some(last), Some(e)) if e + 1 + word > width.saturating_sub(1) => {
                last.push(' ');
                last.push_str(t);
            }
            _ => lines.push(t.to_owned()),
        }
        end = Some(raw.width());
    }
    lines.join("\n")
}

/// A question's text from its rows (wrapped: joined with a space). A long
/// question's wrapped rows are drawn after a layout border, `│` and a
/// space at the column where the text starts or left of it: the border is
/// not text. On the first row it is taken off only where the rows after it
/// have it at the same column (a box around the text). A `│` or `|`
/// elsewhere is the question's own.
fn question_text(rows: &[&str]) -> String {
    // The column of a row's leading border, if it has one.
    let border = |t: &str| -> Option<usize> {
        let lead = t.chars().take_while(|c| *c == ' ').count();
        let mut rest = t.chars().skip(lead);
        (rest.next() == Some('│') && rest.next().is_none_or(|c| c == ' ')).then_some(lead)
    };
    let start = rows.first().map_or(0, |t| t.chars().take_while(|c| *c == ' ').count());
    let after: Vec<Option<usize>> = rows.iter().skip(1).map(|t| border(t)).collect();
    // Every continuation row with a border has it at one column, at or left of the text's start.
    let col = after.iter().flatten().next().copied().filter(|c| *c <= start + 2 && after.iter().flatten().all(|x| x == c));
    let strip = |t: &str| -> String {
        let lead = t.chars().take_while(|c| *c == ' ').count();
        t.chars().skip(lead + 1).collect::<String>().trim().to_owned()
    };
    rows.iter()
        .enumerate()
        .map(|(i, t)| match col {
            Some(c) if border(t) == Some(c) && (i > 0 || after.iter().all(|x| *x == Some(c))) => strip(t),
            _ => t.trim().to_owned(),
        })
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// The tabs of a question dialog's header, "←  ☐ Output  ☒ Levels  ✔
/// Submit  →": one page per question (its name; answered when ☒), the
/// last tab "✔ Submit". `None` for any other header ("☐ Colour": one
/// question without tabs).
fn tabs(header: &str) -> Option<Pages> {
    let inner = header.trim().strip_prefix('←')?.strip_suffix('→')?;
    let mut tabs: Vec<(char, String)> = Vec::new();
    for c in inner.chars() {
        if matches!(c, '☐' | '☒' | '☑' | '✔') {
            tabs.push((c, String::new()));
        } else if let Some(t) = tabs.last_mut() {
            t.1.push(c);
        } else if !c.is_whitespace() {
            return None;
        }
    }
    let (last, submit) = tabs.pop()?;
    if last != '✔' || submit.trim() != "Submit" || tabs.is_empty() || tabs.iter().any(|(m, _)| *m == '✔') {
        return None;
    }
    Some(Pages {
        names: tabs.iter().map(|(_, n)| n.trim().to_owned()).collect(),
        answered: tabs.iter().map(|(m, _)| *m != '☐').collect(),
        tabs: true,
        ..Pages::default()
    })
}

/// Whether the row's text from char `from` on is drawn dim: faint or a
/// gray foreground. Claude Code draws a question's empty write-in row gray:
/// 256-colour 246 in a tmux read, RGB 153,153,153 in Herdr's.
fn dim_from(row: &Row, from: usize) -> bool {
    row.text.chars().enumerate().skip(from).filter(|(_, c)| !c.is_whitespace()).all(|(i, _)| row.faint_at(i) || row.fg(i).is_some_and(gray))
}

/// A gray foreground: 256-colour 8 or 232–250, or an RGB gray between
/// dark and light.
fn gray(c: Color) -> bool {
    if c == DEFAULT || c & BASIC != 0 {
        return false;
    }
    if c & INDEXED != 0 {
        let n = c & 0xff;
        return n == 8 || (232..=250).contains(&n);
    }
    let (r, g, b) = (c >> 16 & 0xff, c >> 8 & 0xff, c & 0xff);
    r == g && g == b && (96..=192).contains(&r)
}

/// The header of one single-choice question without tabs, "☐ Fruit".
fn one_question(header: &str) -> Option<Pages> {
    let t = header.trim();
    let mark = t.chars().next().filter(|c| matches!(c, '☐' | '☒' | '☑'))?;
    let name = t[mark.len_utf8()..].trim();
    if name.is_empty() || name.contains(['☐', '☒', '☑', '✔', '←', '→']) {
        return None;
    }
    Some(Pages { names: vec![name.to_owned()], answered: vec![mark != '☐'], ..Pages::default() })
}

/// The header of a question form of Claude Code 2.1.341 on, "Ask" (bold)
/// then:
///
/// - one question (one choice or several): " · " and its name, "Ask ·
///   Fruit"; no tabs, no review: Enter on a choice, or on the "Submit" row
///   under several choices, sends it;
/// - several questions: tabs, "Ask  Day ✔   Food   Submit": each name
///   (" ✔" once answered) between single spaces of its own, one space
///   between tabs, the tab shown drawn reversed (not read), "Submit" last
///   (the review). A narrow pane wraps the tabs onto more rows; they come
///   joined, a name never holds two spaces in a row.
fn ask_header(header: &str) -> Option<Pages> {
    let t = header.trim();
    if let Some(name) = t.strip_prefix("Ask · ").map(str::trim) {
        return (!name.is_empty()).then(|| Pages { names: vec![name.to_owned()], answered: vec![false], ..Pages::default() });
    }
    let mut cells: Vec<&str> = t.strip_prefix("Ask  ")?.split("  ").map(str::trim).filter(|c| !c.is_empty()).collect();
    if cells.pop()? != "Submit" || cells.is_empty() {
        return None;
    }
    let (names, answered) = cells
        .iter()
        .map(|c| match c.strip_suffix('✔') {
            Some(n) => (n.trim_end().to_owned(), true),
            None => ((*c).to_owned(), false),
        })
        .unzip();
    Some(Pages { names, answered, tabs: true, ..Pages::default() })
}

/// The review of a 2.1.341 form (its "Submit" tab), from its rows above the
/// options ("Submit answers", "Cancel"): one row per question in tab
/// order, the tab's name and ":" (bold), then the answer at one column
/// (choices joined with ", "), a long answer continued on rows indented to
/// that column; "Not answered" (gray) for a question without one. The rows
/// with an answer, and whether one has none; `None` for rows of another
/// shape.
fn ask_review(s: &Screen, rows: &[usize], names: &[String]) -> Option<(Vec<ReviewRow>, bool)> {
    let mut out: Vec<ReviewRow> = Vec::new();
    let mut unanswered = false;
    // The next name; whether a continuation row goes on the last answer.
    let mut k = 0;
    let mut open = false;
    for &r in rows {
        let raw = s.text(r);
        let t = raw.trim();
        if let Some(a) = names.get(k).and_then(|n| t.strip_prefix(n.as_str())).and_then(|x| x.strip_prefix(':')) {
            let a = a.trim();
            let row = &s.rows[r];
            k += 1;
            open = !(a == "Not answered" && (!row.styled() || dim_from(row, raw.chars().count() - a.chars().count())));
            if open {
                out.push(ReviewRow { question: names[k - 1].clone(), answer: a.to_owned() });
            } else {
                unanswered = true;
            }
        } else if open && raw.starts_with("   ") {
            let last = out.last_mut().expect("open");
            last.answer.push(' ');
            last.answer.push_str(t);
        } else {
            return None;
        }
    }
    (k == names.len()).then_some((out, unanswered))
}

/// The review tab's rows between "Review your answers" and "Ready to
/// submit your answers?": " ● <question>" then "   → <answer>", a long one
/// continued on rows indented under it. A long question (2.1.332) is drawn
/// after a layout rail, " │ ● <question>" and " │   <more>", its answer
/// without one: the rail before the text is not the question's, a `│` or
/// `|` further on is. An answer without its question reads nothing.
fn review_rows(s: &Screen, from: usize, to: usize) -> Vec<ReviewRow> {
    let mut out: Vec<ReviewRow> = Vec::new();
    // The part a continuation row goes on: the question (false) or the answer (true).
    let mut open: Option<bool> = None;
    for r in from..to {
        let raw = review_unrailed(s.text(r));
        let t = raw.trim();
        if t.is_empty() {
            open = None;
        } else if let Some(q) = t.strip_prefix('●') {
            out.push(ReviewRow { question: q.trim().to_owned(), answer: String::new() });
            open = Some(false);
        } else if let Some(a) = t.strip_prefix('→') {
            match out.last_mut() {
                Some(row) if open == Some(false) => {
                    row.answer = a.trim().to_owned();
                    open = Some(true);
                }
                _ => return Vec::new(),
            }
        } else if let (Some(part), true, Some(row)) = (open, raw.starts_with("  "), out.last_mut()) {
            let to = if part { &mut row.answer } else { &mut row.question };
            to.push(' ');
            to.push_str(t);
        } else {
            open = None;
        }
    }
    out
}

/// A review row with its leading layout rail (" │ ", at the indent) drawn
/// as blanks, so it reads as the row without one; other rows as they are.
fn review_unrailed(t: &str) -> std::borrow::Cow<'_, str> {
    let lead = t.len() - t.trim_start_matches(' ').len();
    match t[lead..].strip_prefix('│') {
        Some(rest) if rest.is_empty() || rest.starts_with(' ') => format!("{} {rest}", " ".repeat(lead)).into(),
        _ => t.into(),
    }
}

/// The options of a startup confirmation (folder trust, the Bypass
/// Permissions warning) above its "Enter to confirm · Esc to …" row `h`:
/// rows "❯ label" (the cursor) and "  label", unnumbered on 2.1.332's
/// folder trust ("1. " numbers are taken off where shown); above them the
/// dialog's rows up to its top rule. `None` without such a rule.
struct ConfirmBlock {
    /// (under the cursor, label), in screen order.
    opts: Vec<(bool, String)>,
    /// The top rule's row.
    top: usize,
    /// The row after the dialog's text (the blank row above the options).
    end: usize,
}

fn confirm_block(s: &Screen, h: usize) -> Option<ConfirmBlock> {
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
        let lead = t.chars().take_while(|c| *c == ' ').count();
        let body = t.trim_start();
        let (sel, label) = match body.strip_prefix('❯') {
            Some(x) => (true, x.trim()),
            None if lead >= 2 => (false, body.trim()),
            None => break,
        };
        let label = match label.split_once(". ") {
            Some((n, rest)) if !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) => rest.trim(),
            _ => label,
        };
        opts.push((sel, label.to_owned()));
    }
    opts.reverse();
    let top = (0..r).rev().take(40).find(|i| rule(s.text(*i), '─') || rule(s.text(*i), '▔'))?;
    Some(ConfirmBlock { opts, top, end: r })
}

/// The dialog's rows above its options, trimmed, blank ones left out.
fn head_rows(s: &Screen, b: &ConfirmBlock) -> Vec<String> {
    (b.top + 1..b.end).map(|i| s.text(i).trim().to_owned()).filter(|x| !x.is_empty()).collect()
}

/// A startup confirmation as a dialog: the first row its title, the
/// options as shown. "No, exit" ends Claude Code: marked, so a session's
/// request never offers or presses it.
fn confirm_dialog(b: &ConfirmBlock, title: String, question: Option<String>, subject: Vec<String>) -> Dialog {
    let selected = b.opts.iter().position(|o| o.0);
    Dialog {
        requester: None,
        kind: DialogKind::Other,
        title,
        question,
        subject,
        options: b
            .opts
            .iter()
            .map(|(_, l)| ShownOption {
                label: l.clone(),
                digit: None,
                key: None,
                description: None,
                takes_text: false,
                ends_agent: l.to_ascii_lowercase().contains("exit"),
                ..Default::default()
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
        // Esc cancels the question: Claude Code does not start (not
        // offered).
        esc: EscMeaning::Unknown,
        progress: None,
    }
}

/// The cached-context confirmation Claude Code shows after `s` in `/model`
/// or `/effort` once the conversation has a turn (2.1.337): under a `▔`
/// rule the title ("Switch model?", "Change effort level?"), the warning
/// rows, and two options, "Yes, switch to <model or level>" (the cursor
/// starts there) and "No, go back", above "Enter to confirm · Esc to
/// cancel". Enter on Yes applies the change for this session only; No and
/// Esc go back to the picker, which stays open.
fn switch_confirm(s: &Screen, h: usize) -> Option<Dialog> {
    let b = confirm_block(s, h)?;
    let head = head_rows(s, &b);
    let title = head.first()?;
    if !SWITCH_CONFIRM_TITLES.contains(&title.as_str()) || b.opts.len() != 2 || !b.opts[0].1.starts_with(SWITCH_CONFIRM_YES) {
        return None;
    }
    let question = (head.len() > 1).then(|| head[1..].join(" "));
    let mut d = confirm_dialog(&b, title.clone(), question, Vec::new());
    d.esc = EscMeaning::Back;
    Some(d)
}

/// The titles of Claude Code's cached-context confirmations
/// ([`switch_confirm`]), and its first option's words before the value.
pub const SWITCH_CONFIRM_TITLES: [&str; 2] = ["Switch model?", "Change effort level?"];
pub const SWITCH_CONFIRM_YES: &str = "Yes, switch to ";

/// The folder trust dialog: "Accessing workspace:", the folder, and two
/// options ("No, exit", "Yes, I trust this folder") above "Enter to confirm
/// · Esc to cancel".
fn trust(s: &Screen, h: usize) -> ScreenState {
    let Some(b) = confirm_block(s, h) else { return ScreenState::Unknown { why: "trust_dialog_unreadable" } };
    let head = head_rows(s, &b);
    if b.opts.len() < 2 || !head.iter().any(|t| t.contains("trust")) {
        return ScreenState::Unknown { why: "trust_dialog_unreadable" };
    }
    let question = head.iter().find(|t| t.contains("trust")).cloned();
    let subject = head.get(1).map(|p| vec![format!("Folder: {p}")]).unwrap_or_default();
    let mut d = confirm_dialog(&b, head.first().cloned().unwrap_or_default(), question, subject);
    d.kind = DialogKind::Trust;
    startup_kinds(&mut d);
    ScreenState::Dialog { dialog: d }
}

/// The kinds of a startup confirmation's options: "No, exit" ends Claude
/// Code (the decline), "Yes, …" is kept for later launches.
fn startup_kinds(d: &mut Dialog) {
    use yahui_protocol::agent::OptionKind;
    for o in &mut d.options {
        o.kind = Some(if o.ends_agent {
            OptionKind::Decline
        } else if o.label.to_ascii_lowercase().starts_with("yes") {
            OptionKind::AllowAlways
        } else {
            OptionKind::Other
        });
    }
}

/// The usage-limit menu above its hint row `h`, by its shape: numbered
/// options (`❯` on one, a wrapped label continued under itself) after a
/// blank row, above them the question (a row ending in "?"), above that a
/// full-width `▔` (or `─`) rule. The question's bold is not read (a
/// [`Screen`] keeps no bold), so a text-only read matches too. The folder
/// trust's options have no numbers and its rows under the rule are no
/// question. `None` for any other shape.
fn limit_menu(s: &Screen, h: usize) -> Option<Dialog> {
    // The option block: the non-blank rows right above the hint.
    let mut end = h;
    while end > 0 && s.rows[end - 1].is_blank() {
        end -= 1;
    }
    let mut first = end;
    while first > 0 && !s.rows[first - 1].is_blank() {
        first -= 1;
    }
    let mut opts: Vec<(bool, String)> = Vec::new();
    let mut col = 0usize;
    for r in first..end {
        let t = s.text(r);
        if let Some((sel, n, c, label)) = option_row(t) {
            if n as usize != opts.len() + 1 {
                return None;
            }
            col = c;
            opts.push((sel, label));
        } else {
            let lead = t.chars().take_while(|c| *c == ' ').count();
            let o = opts.last_mut().filter(|_| lead >= col)?;
            o.1.push(' ');
            o.1.push_str(t.trim());
        }
    }
    if opts.len() < 2 || opts.iter().filter(|o| o.0).count() != 1 {
        return None;
    }
    // The question, one blank row at most between it and the options, and
    // the rule right above it.
    let q = (first.saturating_sub(2)..first).rev().find(|i| !s.rows[*i].is_blank())?;
    let question = s.text(q).trim();
    if !question.ends_with('?') || option_row(s.text(q)).is_some() || q == 0 || !(rule(s.text(q - 1), '▔') || rule(s.text(q - 1), '─')) {
        return None;
    }
    Some(Dialog {
        requester: None,
        kind: DialogKind::Question,
        // The question is the whole of it: no title of its own.
        title: String::new(),
        question: Some(question.to_owned()),
        subject: Vec::new(),
        options: opts
            .iter()
            .enumerate()
            .map(|(i, (_, l))| ShownOption { label: l.clone(), digit: Some(i as u32 + 1), key: None, description: None, takes_text: false, ends_agent: false, ..Default::default() })
            .collect(),
        selected: opts.iter().position(|o| o.0),
        chosen: None,
        on_submit: false,
        confirm: Confirm::Enter,
        horizontal: false,
        // What Esc does here is not observed: not offered.
        esc: EscMeaning::Unknown,
        progress: None,
        answer_in_terminal: None,
        opens_with: None,
        input_below: None,
        pages: None,
        form: None,
        ends: None,
    })
}

/// The row "Enter to confirm · Esc to …" a startup confirmation ends with
/// ([`live_row`]; what is drawn under it is not read), "enter to confirm ·
/// esc to cancel" from 2.1.341: compared without case.
fn confirm_hint(s: &Screen) -> Option<usize> {
    live_row(s, |t| t.to_lowercase().starts_with("enter to confirm")).map(|(i, _)| i)
}

/// Claude Code's screens while it starts (2.1.332, observed in test
/// sessions; written-down shapes in `tests/fixtures/screens/claude/launch-*`):
///
/// | Screen | Read as |
/// | --- | --- |
/// | "Accessing workspace:" over "No, exit" / "Yes, I trust this folder" | `trust`; "No, exit" is the decline |
/// | the warning naming "Bypass Permissions mode" over "No, exit" / "Yes, I accept" (first `yolo` launch, after the trust) | `yolo_confirm`; "No, exit" is the decline |
/// | "Select login method:" over numbered options | `signed_out` |
/// | "Security notes" over "Press Enter to continue" | `first_run_setup` |
/// | the text style choice (Auto, dark and light modes; numbered or not) | `first_run_setup` |
/// | the input box | ready |
pub fn launch(s: &Screen) -> crate::launch::LaunchScreen {
    use crate::launch::{self as l, LaunchScreen};
    use yahui_protocol::agent::{LaunchReason, RequestKind};
    if let Some(h) = confirm_hint(s) {
        // The usage-limit menu has the same hint row: a session's dialog,
        // not a startup confirmation.
        if let Some(d) = limit_menu(s, h) {
            return LaunchScreen::Unknown { why: "unknown_dialog", detail: d.question.as_deref().and_then(l::clip) };
        }
        let Some(b) = confirm_block(s, h).filter(|b| b.opts.len() >= 2) else {
            return LaunchScreen::Unknown { why: "dialog_unreadable", detail: l::prominent_line(s) };
        };
        let paras = l::paragraphs(s, b.top + 1, b.end);
        if paras.is_empty() {
            return LaunchScreen::Unknown { why: "dialog_unreadable", detail: l::prominent_line(s) };
        }
        let all = paras.join(" ").to_ascii_lowercase();
        if all.contains("bypass permissions") {
            // Both answers are kept for later launches.
            let mut d = confirm_dialog(&b, paras[0].clone(), None, Vec::new());
            startup_kinds(&mut d);
            return l::ask(RequestKind::YoloConfirm, d, Some(paras[1..].join("\n\n")), None);
        }
        if all.contains("trust") {
            let ScreenState::Dialog { dialog } = trust(s, h) else {
                return LaunchScreen::Unknown { why: "trust_dialog_unreadable", detail: l::clip(&paras[0]) };
            };
            let message = paras.get(2..).map(|p| p.join("\n\n"));
            return l::ask(RequestKind::Trust, dialog, message, None);
        }
        return LaunchScreen::Unknown { why: "unknown_dialog", detail: paras.first().and_then(|p| l::clip(p)) };
    }
    if let Some((_, t)) = live_row(s, |t| t.starts_with("Select login method")) {
        return LaunchScreen::NeedsTerminal { reason: LaunchReason::SignedOut, detail: l::clip(&t) };
    }
    if let Some((i, _)) = live_row(s, |t| t.contains("Press Enter to continue")) {
        if let Some(t) = (i.saturating_sub(16)..i).rev().map(|k| s.text(k).trim()).find(|t| t.starts_with("Security notes")) {
            return LaunchScreen::NeedsTerminal { reason: LaunchReason::FirstRunSetup, detail: l::clip(t) };
        }
    }
    // The question, then one style per row below it, unnumbered in 2.1.332
    // ("❯ ✔ Auto (match terminal)", "Dark mode", …) with a code preview and
    // the syntax theme row under them.
    if let Some(q) = (0..s.rows.len()).find(|i| s.text(*i).to_ascii_lowercase().contains("text style")) {
        let style = |t: &str| t.trim_start_matches(|c: char| c.is_whitespace() || c.is_ascii_digit() || matches!(c, '❯' | '✔' | '.')).to_owned();
        let modes = |m: &str| (q + 1..s.rows.len()).any(|i| style(s.text(i)).starts_with(m));
        if modes("Dark mode") && modes("Light mode") {
            return LaunchScreen::NeedsTerminal { reason: LaunchReason::FirstRunSetup, detail: l::clip(s.text(q)) };
        }
    }
    l::from_reader(s, read(s))
}

/// The lowest row whose trimmed text passes `f`, and that text; none while
/// the input box is drawn (Claude Code's startup screens and dialogs
/// replace it, so such a row above the box is the transcript's).
fn live_row(s: &Screen, f: impl Fn(&str) -> bool) -> Option<(usize, String)> {
    if input_box(s).is_some() {
        return None;
    }
    let i = s.lowest_from(0, |i| f(s.text(i).trim()))?;
    Some((i, s.text(i).trim().to_owned()))
}

/// Whether Claude Code's input box is drawn ([`input_box`]): its pickers
/// and dialogs replace it.
pub(crate) fn box_drawn(s: &Screen) -> bool {
    input_box(s).is_some()
}

/// The input box's rules `(upper, lower)`, by the shared finder
/// ([`composer`]): the lowest `❯` row at column 0, a rule right above it
/// and a rule as wide at most 11 rows under it, no rule between. What
/// Claude Code draws under the box has no fixed height (the mode row, a
/// status line, the list of background agents with a row each; 2.1.337),
/// so the box is found by its own shape, not by its distance from the
/// bottom. The transcript's `❯` prompts have no rules around them, and a
/// dialog's rows under its top rule are not a `❯` row at column 0.
///
/// The lower rule is a plain run of `─` from column 0. The upper rule is as
/// many terminal cells wide: a plain run of `─` too, or the session's name
/// between `─` ([`titled_rule`]). Claude Code draws both as wide as the pane
/// (seen at 119 columns; at 60, 34, 22, 17 and 12 with and without a name,
/// 2.1.332), so a pane narrower than [`rule`]'s 20 columns (a split tab on a
/// phone: about 17) has shorter rules. The widths are compared in cells, not
/// characters (a name with double-width characters); rules of different
/// widths are no box, nor are rules narrower than [`NARROW_RULE`] cells.
fn input_box(s: &Screen) -> Option<(usize, usize)> {
    let c = composer::find(s, &BOX)?;
    Some((c.upper?, c.lower?))
}

/// Claude Code's input box for the shared finder: always ruled; its
/// transcript draws no echo a styled read must tell apart (the prompts in
/// it have no rules); the placeholder faint with the cursor on it.
const BOX: composer::Spec = composer::Spec {
    marks: &['❯'],
    upper_rule: box_rule,
    lower_rule: lower_rule,
    max_rows: 11,
    echo: no_echo,
    unruled: None,
    placeholder: composer::Placeholder::FaintWithCursor,
};

fn lower_rule(t: &str) -> Option<usize> {
    if t.chars().all(|c| c == '─') {
        box_rule(t)
    } else {
        None
    }
}

fn no_echo(_: &Row) -> bool {
    false
}

/// The narrowest pane whose input box rules are read.
const NARROW_RULE: usize = composer::MIN_RULE;

/// A row that can be a rule of the input box, and its width in terminal
/// cells: from column 0 all `─`, or a [`titled_rule`]; at least
/// [`NARROW_RULE`] cells wide.
fn box_rule(t: &str) -> Option<usize> {
    let w = UnicodeWidthStr::width(t);
    (w >= NARROW_RULE && (t.chars().all(|c| c == '─') || titled_rule(t))).then_some(w)
}

/// The input box's upper rule once the session has a name (2.1.332): any
/// number of `─` from column 0 (none when the pane is too narrow), a space,
/// the name (cut with "…" when it does not fit; never two spaces in a row),
/// a space and `─` to the end: "──── name ─", "─ name ─", " na… ─".
fn titled_rule(t: &str) -> bool {
    let Some(r) = t.trim_start_matches('─').strip_prefix(' ') else { return false };
    let Some(name) = r.trim_end_matches('─').strip_suffix(' ') else { return false };
    r.ends_with('─') && !name.is_empty() && !name.starts_with(' ') && !name.contains("  ")
}

/// The input box: empty, a draft, or the slash menu over it.
fn input(s: &Screen) -> ScreenState {
    if s.last_nonblank().is_none() {
        return ScreenState::Unknown { why: "blank_screen" };
    }
    let Some(c) = composer::find(s, &BOX) else { return ScreenState::Unknown { why: "no_input_box" } };
    let upper = c.first();
    let rest = s.text(c.top).strip_prefix('❯').unwrap_or_default();
    // The slash menu sits right above the box: rows "  ❯ /name   …" or
    // "    /name   …".
    let menu = upper > 0 && {
        let t = s.text(upper - 1);
        let b = t.trim_start().trim_start_matches('❯').trim_start();
        t.starts_with("  ") && b.starts_with('/') && b.len() > 1
    };
    if menu && rest.trim_start().starts_with('/') {
        return ScreenState::Menu { menu: MenuKind::Slash, dismiss: None };
    }
    // The placeholder ("Press up to edit queued messages", a prompt
    // suggestion, also wrapped over rows) is faint, the cursor cell on its
    // first letter drawn in reverse video and not faint (2.1.332): every
    // visible cell after the `❯` is faint or is the one reverse-video
    // cell, and at least one is faint. A lone reverse-video cell is typed
    // text with the cursor on it, as is any cell drawn plainly. A read
    // without styles has no faint cells: its text is a draft, except the
    // words of the placeholder drawn while messages are held, under their
    // hint row ([`holds_only_the_queue_placeholder`]).
    let input = match composer::content(s, &c, BOX.placeholder) {
        InputBox::Draft if holds_only_the_queue_placeholder(s, &c) => InputBox::Empty,
        other => other,
    };
    ScreenState::Input { input }
}

/// The placeholder of Claude Code's empty box while it holds messages
/// (2.1.332, 2.1.357).
const QUEUE_PLACEHOLDER: &str = "Press up to edit queued messages";

/// Whether the box `c` holds exactly [`QUEUE_PLACEHOLDER`] (its rows
/// joined, so also wrapped) with the held messages' hint row above it:
/// Claude Code draws those words only into an empty box, and only while
/// it holds messages. This tells the placeholder from typed text in any
/// read, styled or not (herdr-core's `terminal.read` has no styles).
fn holds_only_the_queue_placeholder(s: &Screen, c: &composer::Composer) -> bool {
    let text: Vec<&str> = (c.top..=c.end).map(|r| if r == c.top { s.text(r).strip_prefix('❯').unwrap_or_default() } else { s.text(r) }).collect();
    squash(&text.join(" ")) == QUEUE_PLACEHOLDER && held_hint(s, c.first()).is_some()
}

/// The hint row under the held messages ([`QUEUED_HINT`]), at most 8 rows
/// above the box's upper rule `upper`: below it only the spinner, its tip
/// and blank rows.
fn held_hint(s: &Screen, upper: usize) -> Option<usize> {
    (upper.saturating_sub(8)..upper).rev().find(|i| queued_hint(s.text(*i).trim()))
}

/// The row under the messages Claude Code holds while it works (2.1.332):
/// "Queued · ctrl+enter to send now" where the terminal reports extended
/// keys (Herdr), "Queued · ctrl+x ctrl+s to send now" where it does not
/// (tmux, observed).
pub const QUEUED_HINT: &str = "Queued · ctrl+enter to send now";

fn queued_hint(t: &str) -> bool {
    t.strip_prefix('⎿').is_some_and(|r| {
        let r = r.trim();
        r.starts_with("Queued · ") && r.ends_with(" to send now")
    })
}

/// The messages Claude Code holds until its turn ends, from its screen
/// (observed 2.1.332): `❯ <text>` rows (wrapped ones continue
/// on rows indented by two spaces), one per message, right above a row
/// `  ⎿  Queued · ctrl+enter to send now`; the spinner and its tip come
/// below, then the input box with the faint placeholder "Press up to edit
/// queued messages". ctrl+enter sends them all at once: the hint goes
/// away at the same moment (the rows stay, now part of the turn), so
/// nothing reads as held after it. Claude's own records say the same
/// (`queue-operation` enqueue / remove, then a `queued_command` per
/// message); the records are what `live.queue` shows, this read is the
/// proof the source asks for before it presses the key.
pub fn queue(s: &Screen) -> Vec<Queued> {
    if hint(s).is_some() {
        return Vec::new();
    }
    let Some((upper, _)) = input_box(s) else { return Vec::new() };
    let Some(h) = held_hint(s, upper) else { return Vec::new() };
    // Up from the hint: the held messages are drawn gray as a whole (a
    // prompt already in the turn has its text white), a blank row between
    // two of them. Without styles a blank row ends them: only the last
    // message (the one over the hint) is certain.
    let mut first = h;
    while first > 0 {
        let row = &s.rows[first - 1];
        let t = row.text.as_str();
        let go = if prompt_row(t).is_some() {
            !row.styled() || row.fg(0) == row.fg(2)
        } else if t.trim().is_empty() {
            s.styled && first < h
        } else {
            t.starts_with("  ") && !t.trim_start().starts_with('⎿')
        };
        if !go {
            break;
        }
        first -= 1;
    }
    let mut out: Vec<Queued> = Vec::new();
    let mut open = false;
    for i in first..h {
        let t = s.text(i);
        if let Some(rest) = prompt_row(t) {
            out.push(Queued { text: rest.trim().to_owned(), delivery: Delivery::Queued, cut: None });
            open = true;
        } else if t.trim().is_empty() {
            open = false;
        } else if open {
            // A wrapped message: its rows go on indented.
            let q = out.last_mut().expect("open");
            q.text.push(' ');
            q.text.push_str(t.trim());
        }
    }
    out
}

/// A `❯ text` row (a space or a no-break space after the mark): the text.
fn prompt_row(t: &str) -> Option<&str> {
    let r = t.strip_prefix('❯')?;
    r.starts_with([' ', '\u{a0}']).then(|| r.trim_start_matches([' ', '\u{a0}']))
}

/// The effort Claude Code shows above its input box ("○ low · /effort",
/// right-aligned; 2.1.332).
pub fn status_line(s: &Screen, _known: &Known) -> Vec<(SettingCategory, String)> {
    let Some((upper, _)) = input_box(s) else { return Vec::new() };
    if upper == 0 {
        return Vec::new();
    }
    let t = s.text(upper - 1).trim();
    if let Some(head) = t.strip_suffix("· /effort") {
        if let Some(level) = head.split_whitespace().last() {
            if level.chars().all(|c| c.is_ascii_alphabetic()) {
                return vec![(SettingCategory::Effort, level.to_owned())];
            }
        }
    }
    Vec::new()
}
