//! pi's and omp's screens (written against pi 1.6.1 and 1.10.0 and omp
//! 18.22.2 to 19.7.1; captures in `tests/fixtures/screens/{pi,omp}/`).
//!
//! pi: the input box is the rows between the last two horizontal rules
//! (`────`, the upper one may carry a label such as `── ⠙ Working ──`),
//! the editor's cursor (a reverse-video cell) in one of its rows, with the
//! footer (working directory, usage, extension statuses: any number of
//! rows) below. A rule in the transcript right above the box (1.10.0's
//! changelog ends with one) or a widget's rule right under it is told from
//! the box's by the cursor (`pi_box`). A selector (`/model`,
//! `/thinking`) replaces the box between the rules and ends with its hint
//! ("… Escape/Ctrl+C to cancel"); the slash menu is drawn below the lower
//! rule (`→ name`, `(1/96)`). pi core has no dialogs of its own.
//!
//! omp: the input box is the row `╰─ text` under the status line, the
//! lowest on the screen; menus are drawn below it (their selected row
//! `❯`), and anything else drawn below it is not read. omp's dialogs are
//! boxes drawn in the box's place (`╭─ Title ──…╮` … `╰──…╯`) with a key
//! hint row (`⏎ confirm · … · ⎋ cancel`), the box's lowest row that is not
//! blank (19.6.1 pads some boxes with a blank row under it): `Ask` (one or
//! more questions with radio options and a Submit row), `Plan Review` and
//! `Exit plan mode?` (19.6.1); the lowest such box on the screen with no
//! input box under it, whatever is drawn under the box. A box is found by
//! its frame at any column: 19.7.1 draws a notice over the middle of the
//! screen at launch, over the status line and the input row. A box whose
//! Esc closes it (`⎋ close`: the `/model` selector, 19.6.1) is a selector
//! the user opened, not a dialog; one whose Esc puts it off (`⎋ Not now`:
//! 19.7.1's notice) is a notice omp offers by itself, read the same way,
//! with Esc as the key that takes it away. Boxes in the transcript (tool
//! rows) have no key hint row and no `❯` cursor, and are above the input
//! box.
//! omp 19.4.9 draws its `Ask` form above the status line and the input box
//! instead, without the key hint row: a box with a dialog's title (`Ask`,
//! `Ask · 1 of 2 answered`), ending right above the status line (blank rows
//! and the working row `⎋ …` between), with the `❯` cursor in it or the
//! status line asking (`❓`, the form without focus after Esc), is that
//! dialog. 19.8.12 draws its tool approval there too (`Allow tool: bash`,
//! with a key hint row under a separator): a permission.

use super::*;
use yahui_protocol::agent::{NotSentReason, Question};

fn is_rule(t: &str) -> bool {
    t.starts_with('─') && t.chars().filter(|&c| c == '─').count() >= 20
}

/// A box row's content: the text between its side borders `│`.
fn box_inner(t: &str) -> &str {
    let t = t.strip_prefix('│').unwrap_or(t);
    let t = t.trim_end();
    t.strip_suffix('│').unwrap_or(t)
}

/// pi's input box `(upper, lower, certain)`: found by its own shape, the
/// lowest match on the screen. Two rules with no rule between them, both as
/// wide as the pane (the same width; the upper one may carry a label
/// instead) and, in a styled read, drawn in the same colour (the editor's
/// border colour), the editor's rows between them, one of them holding the
/// editor's cursor: a cell in reverse video, after the text or on it
/// (observed 1.6.1 and 1.10.0; the only reverse-video cell on every screen
/// observed). What pi and its extensions draw under the lower rule (the
/// footer's rows, status rows, widgets, the slash menu) has no fixed height
/// and is not part of it.
///
/// A rule of the same look can sit right above the box or right under it:
/// the transcript's (1.10.0 ends the changelog it shows after an update
/// with one, drawn in the editor's colour in the session observed) or an
/// extension widget's under the editor (observed, in another colour). Two such pairs then
/// share a rule, and the box is the one holding the cursor. When neither
/// or both do (a text read has no styles), the lower pair is taken and is
/// not `certain`.
fn pi_box(s: &Screen) -> Option<(usize, usize, bool)> {
    let last = s.last_nonblank()?;
    let rules: Vec<usize> = (0..=last).filter(|&i| is_rule(s.text(i))).collect();
    let width = |i: usize| s.text(i).chars().count();
    let labelled = |i: usize| s.text(i).chars().any(|c| c != '─');
    let pair = |a: usize, b: usize| (labelled(a) || width(a) == width(b)) && s.rows[a].fg(0) == s.rows[b].fg(0);
    let k = (0..rules.len().saturating_sub(1)).rev().find(|&k| pair(rules[k], rules[k + 1]))?;
    if k == 0 || !pair(rules[k - 1], rules[k]) {
        return Some((rules[k], rules[k + 1], true));
    }
    let cursor = |a: usize, b: usize| (a + 1..b).any(|i| s.rows[i].has_reverse());
    Some(match (cursor(rules[k - 1], rules[k]), cursor(rules[k], rules[k + 1])) {
        (true, false) => (rules[k - 1], rules[k], true),
        (false, true) => (rules[k], rules[k + 1], true),
        _ => (rules[k], rules[k + 1], false),
    })
}

/// pi's screen reader.
pub fn read_pi(s: &Screen) -> ScreenState {
    let Some(last) = s.last_nonblank() else { return ScreenState::Unknown { why: "blank" } };
    let Some((r1, r2, certain)) = pi_box(s) else { return ScreenState::Unknown { why: "no_input_box" } };
    // Right under the lower rule: the slash menu (`→ name` rows, items
    // indented, a counter `(1/96)`) over the footer.
    let mut menu = (r2 + 1..=last).map(|i| s.text(i)).take_while(|t| t.starts_with("→ ") || t.starts_with("  "));
    if menu.any(|t| t.starts_with("→ ") || is_counter(t)) {
        return ScreenState::Menu { menu: MenuKind::Slash, dismiss: None };
    }
    if r2 == last {
        return ScreenState::Unknown { why: "no_footer" };
    }
    let inner: Vec<usize> = (r1 + 1..r2).collect();
    if inner.iter().any(|&i| {
        let t = s.text(i);
        t.contains("to cancel") && (t.contains("Escape") || t.contains("Esc"))
    }) {
        return ScreenState::Menu { menu: MenuKind::Picker, dismiss: None };
    }
    if inner.len() > 30 {
        return ScreenState::Unknown { why: "no_input_box" };
    }
    match input_rows(s, &inner, 0) {
        // The pair above may be the box and hold a draft: never read as empty.
        ScreenState::Input { input: InputBox::Empty } if !certain => ScreenState::Input { input: InputBox::Unreadable },
        other => other,
    }
}

fn is_counter(t: &str) -> bool {
    let t = t.trim();
    t.starts_with('(') && t.ends_with(')') && t[1..t.len() - 1].split_once('/').is_some_and(|(a, b)| {
        a.chars().all(|c| c.is_ascii_digit()) && b.chars().all(|c| c.is_ascii_digit()) && !a.is_empty()
    })
}

/// Empty or draft from the rows of an input box (`skip`: characters of a
/// prompt mark on the first row). Without styles, any text is a draft:
/// pi was not seen drawing a placeholder (omp: [`omp_input`]).
fn input_rows(s: &Screen, rows: &[usize], skip: usize) -> ScreenState {
    let mut any = false;
    let mut faint_only = true;
    for (k, &i) in rows.iter().enumerate() {
        let r = &s.rows[i];
        let from = if k == 0 { skip } else { 0 };
        if r.text.chars().skip(from).all(char::is_whitespace) {
            continue;
        }
        any = true;
        if r.faint_from(from) != Some(true) {
            faint_only = false;
        }
    }
    let input = if !any || faint_only { InputBox::Empty } else { InputBox::Draft };
    ScreenState::Input { input }
}

/// omp's input box row `╰─ text`: found by its own shape, the lowest match
/// on the screen. A `╰─` row at column 0 that is not a box's bottom border
/// (`╰…╯`), with the status line (" π > …", " ⠹ 10s > …") right above it.
/// Tool boxes in the transcript end with `╯`, and the transcript's own rows
/// are indented. `Err`: why there is none.
fn omp_box_row(s: &Screen) -> Result<usize, &'static str> {
    let last = s.last_nonblank().ok_or("blank")?;
    let mut rows = (0..=last).rev().filter(|&i| s.text(i).starts_with("╰─") && !s.text(i).ends_with('╯')).peekable();
    if rows.peek().is_none() {
        return Err("no_input_box");
    }
    rows.find(|&b| b > 0 && s.text(b - 1).contains(" > ")).ok_or("no_status_line")
}

/// The box whose bottom border is row `end`, found by its frame at any
/// column, as a screen of its own ([`omp_box`] and [`interactive_box`]
/// read it): its bottom row `╰─…╯`, the nearest row above it starting `╭`
/// at the same column, the left border of every row between in that
/// column, and nothing but blanks left of it on any of these rows. omp
/// draws its dialogs and selectors at column 0 in the input box's place;
/// 19.7.1 draws a notice over the middle of the screen (blank to its left,
/// the status line it covers still showing right of its top corner). The
/// box's screen keeps the row indices: the box's rows from its left border
/// on, the top row up to its corner `╮`, every other row blank, no styles
/// (omp's boxes are read by their text).
fn omp_frame(s: &Screen, end: usize) -> Option<Screen> {
    let col = s.text(end).chars().position(|c| !c.is_whitespace())?;
    // Row `i` from the frame's column on, when only blanks are left of it.
    let from = |i: usize| -> Option<&str> {
        let t = s.text(i);
        let (k, _) = t.char_indices().nth(col)?;
        t[..k].chars().all(char::is_whitespace).then(|| &t[k..])
    };
    let bottom = from(end)?;
    if !(end > 0 && bottom.starts_with('╰') && bottom.ends_with('╯')) {
        return None;
    }
    let top = (0..end).rev().find(|&i| from(i).is_some_and(|r| r.starts_with('╭')))?;
    let mut rows = vec![Row::default(); s.rows.len()];
    for (i, row) in rows.iter_mut().enumerate().take(end + 1).skip(top) {
        let r = from(i)?;
        let r = if i == top { r.find('╮').map_or(r, |k| &r[..k + '╮'.len_utf8()]) } else { r };
        *row = Row::new(r);
    }
    Some(Screen { rows, styled: false })
}

/// The bottom border `end` of a box omp asks or offers a choice in (its
/// dialogs, selectors and notices), on the box's screen ([`omp_frame`]):
/// framed by `│` rows (`├` for a separator), its key hint row
/// ([`box_hint`]) naming `⏎` or `↑/↓`, or a row with omp's `❯` cursor in
/// it.
fn interactive_box(s: &Screen, end: usize) -> bool {
    let t = s.text(end);
    if !(end > 0 && t.starts_with('╰') && t.ends_with('╯')) {
        return false;
    }
    let Some(top) = (0..end).rev().find(|&i| s.text(i).starts_with('╭')) else { return false };
    let framed = (top + 1..end).all(|i| s.text(i).starts_with('│') || s.text(i).starts_with('├'));
    let hint = box_hint(s, top, end);
    let cursor = (top + 1..end).any(|i| box_inner(s.text(i)).trim_start().starts_with("❯ "));
    framed && (hint.contains('⏎') || hint.contains("↑/↓") || cursor)
}

/// The row of the box from `top` to `end` (its borders) where omp puts its
/// key hint: the lowest one that is not blank. Right above the bottom
/// border (18.22.2 to 19.4.9), or above a blank row ("Exit plan mode?",
/// 19.6.1).
fn hint_row(s: &Screen, top: usize, end: usize) -> Option<usize> {
    (top + 1..end).rev().find(|&i| !box_inner(s.text(i)).trim().is_empty())
}

/// The key hint of the box from `top` to `end` ([`hint_row`]), trimmed.
fn box_hint(s: &Screen, top: usize, end: usize) -> &str {
    hint_row(s, top, end).map_or("", |i| box_inner(s.text(i)).trim())
}

/// omp's screen reader.
pub fn read_omp(s: &Screen) -> ScreenState {
    if s.last_nonblank().is_none() {
        return ScreenState::Unknown { why: "blank" };
    }
    // The live part of the screen: under the input box row when there is
    // one (what is above it is the transcript), else all of it.
    let live = omp_box_row(s).map_or(0, |b| b + 1);
    let lowest = (live..s.rows.len()).rev().find_map(|i| omp_frame(s, i).filter(|f| interactive_box(f, i)).map(|f| (i, f)));
    if let Some((end, frame)) = lowest {
        return omp_box(&frame, end);
    }
    // The rewind / history view: a hint row with "⏎ rewind".
    if s.lowest_from(live, |i| s.text(i).contains("⏎ rewind")).is_some() {
        return ScreenState::Menu { menu: MenuKind::History, dismiss: None };
    }
    let b = match omp_box_row(s) {
        Ok(b) => b,
        Err(why) => return ScreenState::Unknown { why },
    };
    if let Some((top, end)) = omp_box_above(s, b) {
        return omp_dialog_above(s, top, end);
    }
    // A menu (`╰─ /` with the command list, `@` files, Tab completions;
    // observed 18.22.2 and 19.4.8) is drawn right under the box and a
    // multi-line draft's rows, its selected row marked `❯`. Anything else
    // under it is not read.
    let below = omp_continuations(s, b).last().unwrap_or(b) + 1;
    if (below..s.rows.len()).take_while(|&i| !s.rows[i].is_blank()).any(|i| s.text(i).starts_with('❯')) {
        return ScreenState::Menu { menu: MenuKind::Slash, dismiss: None };
    }
    omp_input(s, b)
}

/// A dialog box omp draws above its input box (the `Ask` form, 19.4.9:
/// the input box and its status line stay drawn under it): `(top, end)`.
/// The box ends right above the status row, with only blank rows and omp's
/// working row (`⎋ …`) between; its title is one of omp's dialogs' (with
/// or without the seconds a counting form shows, [`omp_title`]); a row
/// in it has omp's cursor `❯`, or the status row is asking (it starts with
/// `❓`: Esc takes the focus out of the form and leaves it open, without
/// the cursor, observed 19.4.9). A box the transcript keeps (a tool's row,
/// an answered `? Ask`, the brief `⢿ Ask` while the tool starts) has
/// another title, and the transcript's rows are not between it and the
/// status row.
fn omp_box_above(s: &Screen, b: usize) -> Option<(usize, usize)> {
    let status = b.checked_sub(1)?;
    let end = (0..status).rev().find(|&i| !(s.rows[i].is_blank() || s.text(i).trim_start().starts_with('⎋')))?;
    let t = s.text(end);
    if !(t.starts_with('╰') && t.ends_with('╯')) {
        return None;
    }
    let top = (0..end).rev().find(|&i| s.text(i).starts_with('╭'))?;
    let framed = (top + 1..end).all(|i| s.text(i).starts_with('│') || s.text(i).starts_with('├'));
    let cursor = (top + 1..end).any(|i| box_inner(s.text(i)).trim_start().starts_with('❯'));
    let asking = s.text(status).trim_start().starts_with('❓');
    (framed && (cursor || asking) && omp_dialog_kind(&omp_title(s, top).0).is_some()).then_some((top, end))
}

/// The kind of omp dialog a box's title names, if it is one.
fn omp_dialog_kind(title: &str) -> Option<DialogKind> {
    match title {
        "Plan Review" => Some(DialogKind::PlanApproval),
        t if t.starts_with("Allow tool: ") => Some(DialogKind::Permission),
        t if omp_ask_count(t).is_some() => Some(DialogKind::Question),
        t if t.to_ascii_lowercase().contains("plan mode") => Some(DialogKind::ModeExit),
        _ => None,
    }
}

/// The title of omp's `Ask` form: `Ask` (`Some(None)`), or with its count
/// `Ask · 1 of 2 answered` (19.4.9, a form of several fields):
/// `Some(Some((answered, fields)))`.
fn omp_ask_count(title: &str) -> Option<Option<(usize, usize)>> {
    if title == "Ask" {
        return Some(None);
    }
    let rest = title.strip_prefix("Ask · ")?.strip_suffix(" answered")?;
    let (a, n) = rest.split_once(" of ")?;
    Some(Some((a.parse().ok()?, n.parse().ok()?)))
}

/// A dialog box above the input box ([`omp_box_above`]). Its keys (19.4.9,
/// observed): ↑/↓ move the cursor; Space marks a radio option and leaves
/// the form open; Enter on a radio option submits the form with it at once;
/// Enter on Submit submits it; Esc only takes the focus out of the form
/// (the composer then shows "↑ answer the questions above"), and ↑ brings
/// it back. Yahui answers only a form of one radio question, with its
/// cursor shown, by Space on the option and Enter on Submit
/// ([`ask::Form::space_picks`]); no typed text, Esc not offered. A form of
/// several fields (its title counts them; a field the cursor left is
/// drawn as a summary), another field kind, a form without the cursor and
/// the other dialogs are answered in the terminal.
fn omp_dialog_above(s: &Screen, top: usize, end: usize) -> ScreenState {
    let (title, left) = omp_title(s, top);
    let kind = omp_dialog_kind(&title).unwrap_or(DialogKind::Other);
    let mut st = match kind {
        DialogKind::Question => omp_ask(s, top, end, EscMeaning::Unknown, None),
        DialogKind::Permission => omp_approval(s, top, end, title.clone()),
        _ => ScreenState::Dialog { dialog: blank_dialog(kind, title.clone(), EscMeaning::Unknown) },
    };
    if let ScreenState::Dialog { dialog: d } = &mut st {
        match omp_ask_count(&title) {
            Some(Some((answered, n))) => {
                d.progress = Some(format!("{answered} of {n} answered"));
                d.answer_in_terminal = Some(if n > 1 { "multiple_questions" } else { "unknown_dialog" });
            }
            Some(None) => {
                let one_radio = d.form.as_ref().is_some_and(|f| matches!(f.fields.as_slice(), [fl] if !fl.multi && !fl.text));
                if !one_radio {
                    d.answer_in_terminal.get_or_insert("unknown_dialog");
                }
                if let Some(f) = d.form.as_mut() {
                    f.space_picks = true;
                    f.types_text = false;
                }
            }
            None => {}
        }
        if !matches!(kind, DialogKind::Question | DialogKind::Permission) {
            d.answer_in_terminal.get_or_insert("unknown_dialog");
        }
    }
    with_countdown(st, left)
}

/// A box's title, and the seconds left that omp draws after it while a
/// form counts down (`ask.timeout`, 19.8.12, observed: `Ask (14s)` down to
/// `Ask (1s)`; the title is `Ask` again in the record's ending).
fn omp_title(s: &Screen, top: usize) -> (String, Option<u32>) {
    let t = box_title(s.text(top));
    let left = t.strip_suffix("s)").and_then(|r| r.rsplit_once(" (")).and_then(|(head, n)| Some((head.to_owned(), n.parse::<u32>().ok()?)));
    match left {
        Some((head, n)) => (head, Some(n)),
        None => (t, None),
    }
}

/// A form that counts down: when the time runs out, omp submits it with
/// the values it holds ("auto-selected after timeout"), so a form of one
/// field takes its chosen radio option (omp marks the recommended one
/// first).
fn with_countdown(mut st: ScreenState, left: Option<u32>) -> ScreenState {
    if let (ScreenState::Dialog { dialog: d }, Some(in_secs)) = (&mut st, left) {
        let one = d.form.as_ref().is_some_and(|f| f.fields.len() == 1);
        d.ends = Some(super::Ends { in_secs, with: d.chosen.filter(|_| one) });
    }
    st
}

/// omp's brand glyph as its symbol sets draw it (`icon.omp`, 18.22.2:
/// unicode, nerd font, ascii), alone or tagged with a profile (`π-work`).
const OMP_BRAND: &[&str] = &["π", "\u{f0d57}", "pi"];

/// The colour of omp's idle brand at the start of the status row `r`: the
/// theme's "dim" (pi-tui `piSegment`: `theme.getFgAnsi("dim")` while no turn
/// runs; a spinner and a timer in the accent while one does). `None`: no
/// styles, or the row does not start with the brand.
fn omp_dim(r: &Row) -> Option<Color> {
    let start = r.text.chars().position(|c| !c.is_whitespace())?;
    let token: String = r.text.chars().skip(start).take_while(|c| !c.is_whitespace()).collect();
    let brand = OMP_BRAND.iter().any(|b| token == *b || token.strip_prefix(b).is_some_and(|t| t.starts_with('-')));
    let fg = r.fg(start)?;
    (brand && fg != DEFAULT).then_some(fg)
}

/// omp's input box row `b` (`╰─ text`): empty or draft. Besides faint
/// text, omp paints a prompt suggestion there (pi-tui `Editor.predictions`
/// ghost text, 18.22.2): a predicted next prompt after the cursor in the
/// theme's "dim" colour, a 24-bit colour that differs by theme. That colour
/// is read off the same screen, from the idle brand on the status row above;
/// characters drawn in it are not the user's. The software cursor bar (`▏`,
/// pi-tui's `inputCursor`) right after the mark, followed by nothing typed,
/// is not text either. Nor is the key hint at the row's right edge
/// ([`omp_key_hint`]). Text in any other colour is a draft (typed text is
/// drawn in the theme's "text" colour, which is never its "dim").
fn omp_input(s: &Screen, b: usize) -> ScreenState {
    let r = &s.rows[b];
    let skip = "╰─".chars().count();
    let dim = omp_dim(&s.rows[b - 1]);
    let end = omp_key_hint(r).unwrap_or(usize::MAX);
    let mut typed = false;
    let mut first = true;
    for (i, c) in r.text.chars().enumerate().skip(skip).take_while(|(i, _)| *i < end) {
        if c.is_whitespace() {
            continue;
        }
        let suggested = r.faint_at(i) || (dim.is_some() && r.fg(i) == dim);
        let cursor = first && c == '▏';
        first = false;
        if !(suggested || cursor) {
            typed = true;
            break;
        }
    }
    // A multi-line draft goes on in rows under the input row, indented by
    // three (observed 19.4.8), also when its first line is empty: text in
    // them that is not the dim suggestion is typed.
    let typed_below = omp_continuations(s, b).any(|k| {
        let row = &s.rows[k];
        row.text.chars().enumerate().any(|(i, c)| !c.is_whitespace() && !row.faint_at(i) && !(dim.is_some() && row.fg(i) == dim))
    });
    ScreenState::Input { input: if typed || typed_below { InputBox::Draft } else { InputBox::Empty } }
}

/// The rows under omp's input row `b` that continue it: next to each other,
/// indented by three.
fn omp_continuations(s: &Screen, b: usize) -> impl Iterator<Item = usize> + '_ {
    (b + 1..s.rows.len()).take_while(move |&i| s.text(i).starts_with("   ") && !s.rows[i].is_blank())
}

/// Where omp's key hint at the right edge of the input box row starts
/// ("⇧⇥ to change thinking effort", 18.22.2, shown with a reasoning model):
/// after a run of four or more spaces, key glyphs (no letters or digits) in
/// one colour, then words in another, every glyph after the keys in the
/// words' colour or, if not a letter or digit, the keys'. Typed text is one
/// colour, so it never reads as a hint; without colours (a text-only read)
/// nothing does.
fn omp_key_hint(r: &Row) -> Option<usize> {
    let chars: Vec<char> = r.text.chars().collect();
    let mut start = chars.len();
    let mut spaces = 0;
    for i in (0..chars.len()).rev() {
        if chars[i] == ' ' {
            spaces += 1;
            if spaces == 4 {
                break;
            }
        } else {
            spaces = 0;
            start = i;
        }
    }
    if spaces < 4 || start >= chars.len() {
        return None;
    }
    let colour = |i: usize| r.fg(i).filter(|c| *c != DEFAULT);
    let keys = colour(start)?;
    let mut words = None;
    let mut keys_end = None;
    for (i, c) in chars.iter().enumerate().skip(start) {
        if c.is_whitespace() {
            continue;
        }
        let fg = colour(i)?;
        if keys_end.is_none() {
            if c.is_alphanumeric() {
                keys_end = Some(i);
            } else if fg == keys {
                continue;
            } else {
                return None;
            }
        }
        if c.is_alphanumeric() || fg != keys {
            match words {
                None if fg != keys => words = Some(fg),
                Some(w) if w == fg => {}
                _ => return None,
            }
        }
    }
    (keys_end.is_some_and(|k| k > start) && words.is_some()).then_some(start)
}

/// The key that puts off a notice omp offers by itself ([`omp_box`]).
const OMP_NOT_NOW: &str = "esc";

/// A box omp asks in, its bottom border at `end` ([`interactive_box`]), on
/// the box's screen ([`omp_frame`]).
fn omp_box(s: &Screen, end: usize) -> ScreenState {
    let Some(top) = (0..end).rev().find(|&i| s.text(i).starts_with('╭')) else {
        return ScreenState::Unknown { why: "box_without_top" };
    };
    if (top + 1..end).any(|i| !(s.text(i).starts_with('│') || s.text(i).starts_with('├'))) {
        return ScreenState::Unknown { why: "box_broken" };
    }
    let (title, left) = omp_title(s, top);
    let hint = box_hint(s, top, end).to_owned();
    let keys = hint.contains('⏎') || hint.contains("↑/↓");
    // A selector the user opened for a command is a picker, never a
    // dialog: a box whose Esc closes it (a dialog's Esc cancels it; `/model`
    // "Models", observed 19.6.1: "… · ⎋ close"), or a list without a hint
    // row with the `❯` cursor on a row that is no radio option (`/effort`
    // "Thinking Level", observed 18.22.2).
    let list = || {
        (top + 1..end).any(|i| {
            let r = box_inner(s.text(i)).trim_start();
            r.strip_prefix("❯ ").is_some_and(|x| !x.starts_with(['◉', '○', '●']))
        })
    };
    // A notice omp offers by itself, not the agent asking: Esc puts it off
    // (`⎋ Not now`; 19.7.1's yearly "Wrapped" notice over the screen at
    // launch, whose Enter plays a full-screen show). It covers the input
    // box and takes the keys typed, as a selector does. Its Esc is the key
    // that takes it away and gives the box back (the hint's own words: not
    // pressed in a test session; a forced send checks that the empty box
    // came back before it types).
    if hint.to_lowercase().contains("⎋ not now") {
        return ScreenState::Menu { menu: MenuKind::Picker, dismiss: Some(OMP_NOT_NOW) };
    }
    if hint.contains("⎋ close") || (!keys && list()) {
        return ScreenState::Menu { menu: MenuKind::Picker, dismiss: None };
    }
    if !keys {
        return ScreenState::Unknown { why: "box_without_hint" };
    }
    let esc = if hint.contains("⎋ cancel") { EscMeaning::Cancel } else { EscMeaning::Unknown };
    if title == "Ask" {
        return with_countdown(omp_ask(s, top, end, esc, Some(&hint)), left);
    }
    match omp_dialog_kind(&title) {
        Some(kind @ (DialogKind::PlanApproval | DialogKind::ModeExit)) => omp_choice(s, top, end, kind, title, esc),
        _ => {
            // A box Yahui does not know: a dialog it cannot answer.
            let mut d = blank_dialog(DialogKind::Other, title, esc);
            d.answer_in_terminal = Some("unknown_dialog");
            ScreenState::Dialog { dialog: d }
        }
    }
}

fn blank_dialog(kind: DialogKind, title: String, esc: EscMeaning) -> Dialog {
    Dialog {
        requester: None,
        kind,
        title,
        question: None,
        subject: Vec::new(),
        options: Vec::new(),
        selected: None,
        chosen: None,
        on_submit: false,
        confirm: Confirm::Enter,
        horizontal: false,
        esc,
        progress: None,
        answer_in_terminal: None,
        opens_with: None,
        input_below: None,
        pages: None,
        form: None,
        ends: None,
    }
}

/// `╭─ Plan Review ───┬───╮` → "Plan Review".
fn box_title(t: &str) -> String {
    let t = t.trim_start_matches('╭');
    let t: String = t.chars().map(|c| if matches!(c, '─' | '┬' | '╮' | '┄') { ' ' } else { c }).collect();
    squash(&t)
}

/// A box with one list of choices, one per row, above its key hint row:
/// Plan Review's "Plan mode - next step" (18.22.2, the cursor `❯` in the
/// box's second column) and "Exit plan mode?" (19.6.1, in its third). The
/// choices are found from omp's cursor, the lowest row above the hint that
/// starts with `❯ ` after its indent: it and the rows next to it whose
/// labels start where the cursor's does (two columns after the `❯`). The
/// question is the paragraph above them: its rows up to a blank row, a
/// separator `├` or the top border, joined.
fn omp_choice(s: &Screen, top: usize, end: usize, kind: DialogKind, title: String, esc: EscMeaning) -> ScreenState {
    let mut d = blank_dialog(kind, title, esc);
    let inner = |i: usize| box_inner(s.text(i));
    let Some((first, cursor, last)) = choice_rows(s, top, end) else {
        d.answer_in_terminal = Some("selection_unreadable");
        return ScreenState::Dialog { dialog: d };
    };
    for i in first..=last {
        let label = inner(i).trim_start();
        let label = label.strip_prefix("❯ ").unwrap_or(label).trim().to_owned();
        d.options.push(ShownOption { label, digit: None, key: None, description: None, takes_text: false, ends_agent: false, ..Default::default() });
    }
    d.selected = Some(cursor - first);
    let mut question: Vec<&str> = (top + 1..first)
        .rev()
        .skip_while(|&i| inner(i).trim().is_empty())
        .take_while(|&i| !inner(i).trim().is_empty() && !s.text(i).starts_with('├'))
        .map(|i| inner(i).trim())
        .collect();
    question.reverse();
    d.question = (!question.is_empty()).then(|| question.join(" "));
    ScreenState::Dialog { dialog: d }
}

/// The rows of the list of choices in the box from `top` to `end`
/// ([`omp_choice`]): `(first, cursor, last)`. `None`: no row has the
/// cursor.
fn choice_rows(s: &Screen, top: usize, end: usize) -> Option<(usize, usize, usize)> {
    let inner = |i: usize| box_inner(s.text(i));
    let indent = |t: &str| t.chars().take_while(|&c| c == ' ').count();
    let hint = hint_row(s, top, end).unwrap_or(end);
    let cursor = (top + 1..hint).rev().find(|&i| inner(i).trim_start().starts_with("❯ "))?;
    let column = indent(inner(cursor)) + 2;
    let choice = |i: usize| i == cursor || (!inner(i).trim().is_empty() && indent(inner(i)) == column);
    let first = (top + 1..cursor).rev().take_while(|&i| choice(i)).last().unwrap_or(cursor);
    let last = (cursor + 1..hint).take_while(|&i| choice(i)).last().unwrap_or(cursor);
    Some((first, cursor, last))
}

/// omp's tool approval (`--approval-mode`; 19.8.12 with `always-ask`,
/// observed for bash in a test session): a box titled `Allow tool: <tool>`
/// above the status line and the input box, as the 19.4.9 `Ask` form is
/// ([`omp_box_above`]); what the call will do (`Command: ls`), the
/// choices one per row with omp's cursor `❯` (`Approve`, `Approve bash
/// for this session`, `Deny`), a separator, and the key hint `↑/↓ choose ·
/// ⏎ select · ⌃⏎/⌃Q approve · ⎋ deny · ⌃O details · type to deny and
/// steer`. Enter takes the choice under the cursor (observed: Enter on
/// `Approve` ran the command). Typed text denies the call and is sent to
/// the model as a steer: Yahui offers only the rows, and a message while
/// the box shows is held (the request is pending).
///
/// What the call will do is read from the rows above the choices, one
/// `Label: value` per row: `Command: …` is the subject's command, any
/// other row is the request's message as shown; a row that is no `Label:
/// value` goes on the row above it (a wrapped value: inferred, only a
/// one-row command was seen). Each choice gets its kind from its words:
/// `Approve` allows once, `Approve … for this session` for the session,
/// `Deny` rejects.
fn omp_approval(s: &Screen, top: usize, end: usize, title: String) -> ScreenState {
    use yahui_protocol::agent::OptionKind;
    let mut st = omp_choice(s, top, end, DialogKind::Permission, title, EscMeaning::Unknown);
    let ScreenState::Dialog { dialog: d } = &mut st else { return st };
    d.question = None;
    let first = choice_rows(s, top, end).map_or(end, |(first, _, _)| first);
    let label = |t: &str| t.split_once(": ").is_some_and(|(k, _)| !k.is_empty() && k.chars().all(|c| c.is_alphanumeric() || c == ' '));
    let mut lines: Vec<String> = Vec::new();
    for i in top + 1..first {
        let t = box_inner(s.text(i)).trim();
        match lines.last_mut() {
            _ if t.is_empty() => {}
            Some(l) if !label(t) => {
                l.push(' ');
                l.push_str(t);
            }
            _ => lines.push(t.to_owned()),
        }
    }
    let mut message: Vec<String> = Vec::new();
    for l in lines {
        match l.strip_prefix("Command: ") {
            Some(c) => d.subject.push(format!("$ {c}")),
            None => message.push(l),
        }
    }
    d.question = (!message.is_empty()).then(|| message.join("\n"));
    for o in &mut d.options {
        let l = o.label.to_ascii_lowercase();
        o.kind = Some(match l.as_str() {
            l if l.starts_with("deny") => OptionKind::RejectOnce,
            l if l.starts_with("approve") && l.contains(" for this session") => OptionKind::AllowAlways,
            l if l.starts_with("approve") => OptionKind::AllowOnce,
            _ => OptionKind::Other,
        });
    }
    st
}

/// omp's `ask` form (observed on 18.22.2; omp's
/// `packages/tui/src/html-form/dialog.ts`): every field of the HTML form in
/// one column, then `Submit`; `❯` is the cursor, ↑/↓ go over every option,
/// text field and Submit. A field is the text above it (a legend at the
/// box's margin, a label indented by two), then radio rows (`○`, `◉`
/// chosen) or checkbox rows (`☐`, `☑` ticked), the group's "Other: type
/// your own" row last (the text typed into it after "Other: "); a text
/// field is its label (where the cursor rests) and its value row `│ …`
/// under it. A form too tall for the box is split into pages (the hint
/// then names a page key): answered in the terminal, as is a dropdown
/// (`‹ value ›`).
fn omp_ask(s: &Screen, top: usize, end: usize, esc: EscMeaning, hint: Option<&str>) -> ScreenState {
    // The rows above the key hint's section; a box without a hint row
    // (above the input box, 19.4.9) is all form.
    let sep = match hint {
        Some(_) => (top + 1..end).rev().find(|&i| s.text(i).starts_with('├')).unwrap_or(end - 1),
        None => end,
    };
    let mut d = blank_dialog(DialogKind::Question, "Ask".into(), esc);
    d.confirm = Confirm::ChooseThenSubmit;
    let rows: Vec<String> = (top + 1..sep)
        .map(|i| {
            let inner = box_inner(s.text(i));
            inner.strip_prefix(' ').unwrap_or(inner).trim_end().to_owned()
        })
        .collect();
    let value_row = |t: &str| t.starts_with("  │") || t == "  │";
    let mut fields: Vec<ask::Field> = Vec::new();
    let (mut marks, mut texts): (Vec<bool>, Vec<Option<String>>) = (Vec::new(), Vec::new());
    // The text since the last field: the next field's question.
    let mut words: Vec<String> = Vec::new();
    let mut submit = None;
    let mut unknown = false;
    let mut summarised = false;
    let mut after_option = false;
    let mut k = 0;
    while k < rows.len() {
        let r = rows[k].as_str();
        k += 1;
        if r.trim().is_empty() {
            after_option = false;
            continue;
        }
        let (cursor, body) = match r.strip_prefix('❯') {
            Some(b) => (true, b.trim_start()),
            None => (false, r.trim_start()),
        };
        let indented = cursor || r.starts_with("  ");
        if let Some((multi, on, label)) = choice_mark(body).filter(|_| indented) {
            let row = d.options.len();
            let other = label.strip_prefix("Other:").map(|t| t.trim().to_owned());
            let same = after_option && fields.last().is_some_and(|f| !f.text && f.multi == multi && f.other.is_none());
            if !same {
                fields.push(ask::Field { question: words.join(" "), multi, rows: Vec::new(), other: None, text: false, summary: false });
                words.clear();
            }
            let f = fields.last_mut().expect("pushed");
            match &other {
                Some(t) => {
                    f.other = Some(row);
                    texts.push((t != "type your own" && !t.is_empty()).then(|| t.clone()));
                }
                None => {
                    f.rows.push(row);
                    texts.push(None);
                }
            }
            marks.push(on);
            if on && !multi && d.chosen.is_none() {
                d.chosen = Some(row);
            }
            if cursor {
                d.selected = Some(row);
            }
            d.options.push(ShownOption { label: label.to_owned(), digit: None, key: None, description: None, takes_text: other.is_some(), ends_agent: false, ..Default::default() });
            after_option = true;
            continue;
        }
        after_option = false;
        if indented && body == "Submit" {
            submit = Some(cursor);
            continue;
        }
        // A field the cursor left, drawn as its summary (19.4.9, the form
        // above the input box): `✓ question` at the margin, then its
        // options in one row indented by three, the chosen ones `✓ label`
        // (a text field's value row is indented by two). Read as a choice
        // field for the walk's last check before Submit; a form first seen
        // so is answered in the terminal (whether the field takes one
        // choice or several is not shown).
        if hint.is_none() && !cursor && !indented {
            if let (Some(q), Some(next)) = (body.strip_prefix("✓ "), rows.get(k).filter(|t| t.starts_with("   ") && !t.starts_with("    "))) {
                let mut field = ask::Field { question: q.trim().to_owned(), multi: false, rows: Vec::new(), other: None, text: false, summary: true };
                for cell in next.trim().split("  ").map(str::trim).filter(|c| !c.is_empty()) {
                    let (on, label) = match cell.strip_prefix("✓ ") {
                        Some(l) => (true, l.trim()),
                        None => (false, cell),
                    };
                    let row = d.options.len();
                    if on && d.chosen.is_none() {
                        d.chosen = Some(row);
                    }
                    field.rows.push(row);
                    marks.push(on);
                    texts.push(None);
                    d.options.push(ShownOption { label: label.to_owned(), digit: None, key: None, description: None, takes_text: false, ends_agent: false, ..Default::default() });
                }
                fields.push(field);
                words.clear();
                summarised = true;
                k += 1;
                continue;
            }
        }
        if body.starts_with('‹') {
            unknown = true;
        }
        // A text field: its label, then its value row(s).
        if indented && !value_row(r) && rows.get(k).is_some_and(|t| value_row(t)) {
            let row = d.options.len();
            let label = body.trim_end_matches(" *").to_owned();
            let mut value: Vec<String> = Vec::new();
            while k < rows.len() && value_row(&rows[k]) {
                value.push(rows[k].trim_start().trim_start_matches('│').trim().to_owned());
                k += 1;
            }
            let v = value.join(" ").trim().to_owned();
            texts.push((!v.is_empty()).then_some(v));
            marks.push(false);
            if cursor {
                d.selected = Some(row);
            }
            d.options.push(ShownOption { label: label.clone(), digit: None, key: None, description: None, takes_text: true, ends_agent: false, ..Default::default() });
            fields.push(ask::Field { question: label, multi: false, rows: vec![row], other: None, text: true, summary: false });
            words.clear();
            continue;
        }
        if value_row(r) {
            unknown = true;
            continue;
        }
        words.push(body.trim_end_matches(" *").to_owned());
    }
    // Text left after the last field (a field drawn in a shape not read,
    // such as 19.4.9's summaries): the form is not read whole.
    if !words.is_empty() || summarised {
        unknown = true;
    }
    d.on_submit = submit == Some(true);
    d.question = fields.first().map(|f| f.question.clone()).filter(|q| !q.is_empty());
    d.subject = fields.iter().skip(1).map(|f| f.question.clone()).collect();
    if hint.is_some_and(|h| h.contains(" page")) {
        d.answer_in_terminal = Some("multiple_questions");
    } else if unknown {
        d.answer_in_terminal = Some("unknown_dialog");
    } else if submit.is_none() || fields.is_empty() || fields.iter().any(|f| !f.text && f.rows.is_empty()) {
        d.answer_in_terminal = Some("no_options");
    } else if d.selected.is_none() && !d.on_submit {
        d.answer_in_terminal = Some("selection_unreadable");
    }
    let mut f = ask::Form::new(ask::FormAgent::Omp, Some(ask::Place::Question(0)), fields.len(), d.options.len());
    f.marks = marks;
    f.texts = texts;
    f.fields = fields;
    // The record holds the form only as markup until it is answered.
    f.screen_alone = true;
    f.sends = d.on_submit;
    d.form = Some(f);
    ScreenState::Dialog { dialog: d }
}

/// A choice row of omp's form after its cursor: the mark and the label.
/// Returns (several choices, marked, label).
fn choice_mark(body: &str) -> Option<(bool, bool, &str)> {
    let mut it = body.chars();
    let (multi, on) = match it.next()? {
        '○' => (false, false),
        '◉' => (false, true),
        '☐' => (true, false),
        '☑' => (true, true),
        _ => return None,
    };
    Some((multi, on, it.as_str().strip_prefix(' ')?.trim()))
}

/// The keys that fill in omp's `ask` form (shown now as `d`) with `wants`,
/// one per field ([`ask`]; observed with 18.22.2,
/// a form of a radio group, a checkbox group and a text field;
/// the rest from omp's `html-form/dialog.ts`):
///
/// - ↑/↓ move over every row; Enter on a radio option picks it ("⏎
///   choose", ◉; the cursor stays); Space on a checkbox ticks or unticks
///   it;
/// - on an "Other" row a paste types into it ("☑ Other: Basil"): a
///   checkbox group's Other is ticked by its text; a radio group's Other
///   text drops the option picked and is the answer (from the source, not
///   observed);
/// - on a text field's label a paste fills its value row;
/// - Enter on Submit sends the form; Esc cancels it (offered as its own
///   option).
///
/// omp 19.4.9's form above the input box ([`omp_dialog_above`]): Enter on
/// a radio option submits the form at once, so the option is picked with
/// Space (◉, the form stays open) and Enter is pressed only on Submit.
///
/// Every field is on the screen at once: before Submit the walk checks
/// each shows its answer ([`all_set`]). A field already holding typed text
/// is left to the terminal.
pub(crate) fn plan(qs: &[Question], wants: &[ask::Want], d: &Dialog, f: &ask::Form) -> Result<Vec<ask::Step>, (NotSentReason, &'static str)> {
    use ask::{Place, Step, Then};
    let at = Place::Question(0);
    if f.fields.len() != qs.len() || f.fields.len() != wants.len() {
        return Err((NotSentReason::AnswerInTerminal, "the form changed; answer in the terminal"));
    }
    let mut steps = Vec::new();
    for (fl, w) in f.fields.iter().zip(wants) {
        if fl.text {
            let row = fl.rows[0];
            if f.texts.get(row).is_some_and(Option::is_some) {
                return Err((NotSentReason::AnswerInTerminal, "a text field already holds text; finish in the terminal"));
            }
            if let Some(t) = &w.text {
                steps.push(Step::Cursor { at, row });
                steps.push(Step::Type { at, text: t.clone(), then: Then::Holds { row, text: t.clone(), marked: false } });
            }
            continue;
        }
        if fl.other.is_some_and(|o| f.texts.get(o).is_some_and(Option::is_some)) {
            return Err((NotSentReason::AnswerInTerminal, "an \"Other\" answer already holds text; finish in the terminal"));
        }
        if fl.multi {
            steps.extend(ask::reconcile(at, f, fl.rows.iter().enumerate().map(|(j, r)| (*r, w.choices.contains(&j))), "space"));
        } else if let Some(j) = w.choices.first() {
            let row = fl.rows[*j];
            if !f.marks.get(row).copied().unwrap_or(false) {
                steps.push(Step::Cursor { at, row });
                let key = if f.space_picks { "space" } else { "enter" };
                steps.push(Step::Key { at, key, then: Then::Mark { row, on: true } });
            }
        }
        if let Some(t) = &w.text {
            let Some(o) = fl.other else {
                return Err((NotSentReason::TextUnsupported, "this question takes no typed answer"));
            };
            steps.push(Step::Cursor { at, row: o });
            steps.push(Step::Type { at, text: t.clone(), then: Then::Holds { row: o, text: t.clone(), marked: true } });
        }
    }
    steps.push(Step::Cursor { at, row: d.options.len() });
    steps.push(Step::Send { at, key: "enter" });
    Ok(steps)
}

/// omp's form shows every field as `wants` sets it: the options picked or
/// ticked and no other, the text typed into Other (marked) and into each
/// text field.
pub(crate) fn all_set(qs: &[Question], wants: &[ask::Want], d: &Dialog, f: &ask::Form) -> bool {
    let typed = |row: usize| f.texts.get(row).cloned().flatten();
    let same = |want: &Option<String>, row: usize| match (want, typed(row)) {
        (Some(t), Some(x)) => ask::bare(t) == ask::bare(&x),
        (None, None) => true,
        _ => false,
    };
    // Each field's options are the question's, by label: a field drawn
    // otherwise (19.4.9's summary at Submit) is checked as well.
    let label = |r: usize| d.options.get(r).map(|o| squash(&o.label));
    f.fields.len() == wants.len()
        && qs.len() == wants.len()
        && f.fields.iter().zip(wants).zip(qs).all(|((fl, w), q)| {
            if fl.text {
                return same(&w.text, fl.rows[0]);
            }
            let named = fl.rows.len() == q.options.len() && fl.rows.iter().zip(&q.options).all(|(r, o)| label(*r) == Some(squash(&o.label)));
            let options = named && fl.rows.iter().enumerate().all(|(j, r)| f.marks.get(*r).copied().unwrap_or(false) == w.choices.contains(&j));
            let other = match fl.other {
                Some(o) => same(&w.text, o) && (w.text.is_none() || f.marks.get(o) == Some(&true)),
                None => w.text.is_none(),
            };
            options && other
        })
}


/// pi's thinking levels as its footer names them.
const PI_LEVELS: &[&str] = &["off", "minimal", "low", "medium", "high", "xhigh", "max"];

/// pi's screens while it starts (1.6.1, observed in test sessions;
/// written-down shapes in `tests/fixtures/screens/pi/launch-*`):
///
/// | Screen | Read as |
/// | --- | --- |
/// | "Trust project folder?" (a folder with project settings, packages or extensions) | `trust`: pi's five options offered; the exit Yahui adds is "Do not trust (this session only)" (nothing saved), then Ctrl+D at the empty input box |
/// | the input box, with or without a "No models available" warning above it | ready (pi without credentials still opens its box) |
pub fn launch_pi(s: &Screen) -> crate::launch::LaunchScreen {
    use crate::launch::{self as l, Act, After, Then};
    use yahui_protocol::agent::RequestKind;
    if let Some((d, message)) = pi_trust(s) {
        let pick = |want: &str| d.options.iter().position(|o| o.label.eq_ignore_ascii_case(want));
        let out = pick("Do not trust (this session only)").or_else(|| pick("Do not trust"));
        let added = out.map(|i| Act { choose: i, then: Some(Then { after: After::InputBox, key: "ctrl+d" }) });
        return l::ask(RequestKind::Trust, d, message, added);
    }
    l::from_reader(s, read_pi(s))
}

/// pi's folder trust prompt, between two rules: the title "Trust project
/// folder?", the folder under it, what pi would load, then one option per
/// row ("Trust", "Trust parent folder (<its path>)", "Trust (this session
/// only)", "Do not trust", "Do not trust (this session only)") with `→` on
/// the selected one (`›`, `>`, `❯` also taken), then the key hint and the
/// lower rule; the lowest such title on the screen. Read only when no
/// input box is drawn under its options (one there makes it the
/// transcript's). The dialog and its text between the folder and the
/// options.
fn pi_trust(s: &Screen) -> Option<(Dialog, Option<String>)> {
    use crate::launch::{paragraphs, unbox};
    let last = s.last_nonblank()?;
    let title = s.lowest_from(0, |i| unbox(s.text(i)).starts_with("Trust project folder"))?;
    let option = |t: &str| -> Option<(bool, String)> {
        let b = unbox(t);
        let (sel, rest) = match b.strip_prefix(['→', '›', '>', '❯']) {
            Some(r) => (true, r.trim().to_owned()),
            None => (false, b),
        };
        let lower = rest.to_ascii_lowercase();
        (lower == "trust" || lower.starts_with("trust ") || lower.starts_with("do not trust")).then_some((sel, rest))
    };
    let first = (title + 1..=last).find(|i| option(s.text(*i)).is_some())?;
    let mut opts = Vec::new();
    let mut end = first;
    while end <= last {
        match option(s.text(end)) {
            Some(o) => opts.push(o),
            None => break,
        }
        end += 1;
    }
    if opts.len() < 2 || pi_box(s).is_some_and(|(upper, _, _)| upper >= end) {
        return None;
    }
    let folder = (title + 1..first).map(|i| unbox(s.text(i))).find(|t| !t.is_empty()).filter(|t| t.starts_with('/') || t.starts_with('~'));
    let selected = opts.iter().position(|o| o.0);
    let mut d = blank_dialog(DialogKind::Trust, unbox(s.text(title)), EscMeaning::Unknown);
    d.subject = folder.iter().map(|f| format!("Folder: {f}")).collect();
    d.options = opts
        .iter()
        .map(|(_, label)| {
            use yahui_protocol::agent::OptionKind;
            let lower = label.to_ascii_lowercase();
            let once = lower.contains("this session only");
            let kind = match (lower.starts_with("do not trust"), once) {
                (true, true) => OptionKind::RejectOnce,
                (true, false) => OptionKind::RejectAlways,
                (false, true) => OptionKind::AllowOnce,
                (false, false) => OptionKind::AllowAlways,
            };
            ShownOption { label: label.clone(), kind: Some(kind), ..Default::default() }
        })
        .collect();
    d.selected = selected;
    d.answer_in_terminal = selected.is_none().then_some("selection_unreadable");
    let paras = paragraphs(s, title + 1, first);
    let message = paras.get(usize::from(folder.is_some())..).map(|p| p.join("\n\n")).filter(|m| !m.is_empty());
    Some((d, message))
}

/// omp's screens while it starts (18.22.2, observed in test sessions;
/// written-down shapes in `tests/fixtures/screens/omp/launch-*`):
///
/// | Screen | Read as |
/// | --- | --- |
/// | the setup wizard "Setup step n of 6", step 1 "Sign in to your providers" | `signed_out` |
/// | its other steps (default model, glyphs, composer, theme, updates) | `first_run_setup` |
/// | the input box | ready |
/// | a notice over the input box that Esc puts off ("⏎ Play  ⎋ Not now", 19.7.1, observed) | ready with a menu over the box (`menu_open`) |
pub fn launch_omp(s: &Screen) -> crate::launch::LaunchScreen {
    use crate::launch::{self as l, unbox, LaunchScreen};
    use yahui_protocol::agent::LaunchReason;
    // The setup wizard: its "Setup step" row anywhere under the input box
    // (the whole screen when there is none).
    let live = omp_box_row(s).map_or(0, |b| b + 1);
    if let Some(step) = s.lowest_from(live, |i| unbox(s.text(i)).starts_with("Setup step")) {
        let title = (step + 1..s.rows.len()).map(|i| unbox(s.text(i))).find(|t| !t.is_empty()).unwrap_or_default();
        let reason = if title.to_ascii_lowercase().contains("sign in") { LaunchReason::SignedOut } else { LaunchReason::FirstRunSetup };
        return LaunchScreen::NeedsTerminal { reason, detail: l::clip(&title) };
    }
    l::from_reader(s, read_omp(s))
}

/// pi's footer (pi 1.6.1, `footer.ts`): the working directory row, then the
/// stats row — token counters and the context ("12.3%/272k", "?/272k",
/// " (auto)") on the left, "[(<provider>) ]<model id>[ • <level>]" right-
/// aligned after a run of spaces ("thinking off" for the level off) — then,
/// with extensions, a row of their statuses. The stats row is found by its
/// context counter, not by its place; a routed model ("… → other • high")
/// or a cut right side is not read. With the provider shown the model is
/// "<provider>/<id>", the form pi's settings use. A model shown without a
/// level (a model without reasoning, or a cut footer) is read only when it
/// is known.
pub fn status_line_pi(s: &Screen, known: &Known) -> Vec<(SettingCategory, String)> {
    // The footer is under the box's lower rule, any number of rows down.
    let Some((_, lower, _)) = pi_box(s) else { return Vec::new() };
    for i in (lower + 1..s.rows.len()).rev() {
        let t = s.text(i).trim_end();
        let Some(gap) = t.rfind("  ") else { continue };
        let (left, right) = (t[..gap].trim(), t[gap..].trim());
        // The stats row ends its left side with the context counter.
        let ctx = left.trim_end_matches(" (auto)").rsplit(' ').next().unwrap_or("");
        let counter = ctx.split_once('/').is_some_and(|(a, b)| (a == "?" || a.ends_with('%')) && b.chars().next().is_some_and(|c| c.is_ascii_digit()));
        if !counter {
            continue;
        }
        return pi_right(right, known);
    }
    Vec::new()
}

fn pi_right(right: &str, known: &Known) -> Vec<(SettingCategory, String)> {
    if right.contains(" → ") {
        return Vec::new();
    }
    let (provider, rest) = match right.strip_prefix('(').and_then(|r| r.split_once(") ")) {
        Some((p, r)) => (Some(p), r),
        None => (None, right),
    };
    let (model, level) = match rest.split_once(" • ") {
        Some((m, "thinking off")) => (m, Some("off")),
        Some((m, l)) if PI_LEVELS.contains(&l) => (m, Some(l)),
        Some(_) => return Vec::new(),
        None => (rest, None),
    };
    if model.is_empty() || model.contains(' ') || model == "no-model" {
        return Vec::new();
    }
    // A narrow footer cuts the right side from its end: with the level
    // shown the model is whole; without it only a known model is read.
    if level.is_none() && !known.is_model(model) && !known.models.iter().any(|m| m.ends_with(&format!("/{model}"))) {
        return Vec::new();
    }
    let model = match provider {
        Some(p) if !p.is_empty() && !p.contains(' ') => format!("{p}/{model}"),
        _ => model.to_owned(),
    };
    let mut v = vec![(SettingCategory::Model, model)];
    if let Some(l) = level {
        v.push((SettingCategory::Effort, l.to_owned()));
    }
    v
}

/// omp's status line (the row above the input box's `╰─`): " π > ◔
/// GPT-6-Luna · Codex > …": the thinking level as its glyph (omp 18.22.2,
/// default symbol set `thinking.*`: ○ minimal, ◔ low, ◑ medium, ◒ high,
/// ◕ xhigh, ◉ max) before the model's display name.
pub fn status_line_omp(s: &Screen, _known: &Known) -> Vec<(SettingCategory, String)> {
    let Ok(boxrow) = omp_box_row(s) else { return Vec::new() };
    for seg in s.text(boxrow - 1).split(" > ") {
        let seg = seg.trim();
        let mut cs = seg.chars();
        let Some(g) = cs.next() else { continue };
        let level = match g {
            '○' => "minimal",
            '◔' => "low",
            '◑' => "medium",
            '◒' => "high",
            '◕' => "xhigh",
            '◉' => "max",
            _ => continue,
        };
        let model = cs.as_str().trim().split(" · ").next().unwrap_or("").trim();
        if model.is_empty() {
            return vec![(SettingCategory::Effort, level.to_owned())];
        }
        return vec![(SettingCategory::Model, model.to_owned()), (SettingCategory::Effort, level.to_owned())];
    }
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    use yahui_protocol::agent::OptionKind;

    fn omp(name: &str) -> String {
        let p = format!("{}/tests/fixtures/screens/omp/{name}.txt", env!("CARGO_MANIFEST_DIR"));
        std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{p}: {e}"))
    }

    fn dialog(st: ScreenState) -> Dialog {
        match st {
            ScreenState::Dialog { dialog } => dialog,
            other => panic!("not a dialog: {other:?}"),
        }
    }

    /// omp 19.8.12's tool approval (`--approval-mode=always-ask`; the shape
    /// seen in a test session for bash, written down by hand): the box
    /// `Allow tool: bash` above the status line and the input box. Before,
    /// the reader took the empty input box under it (`input_empty`): no
    /// card, and a forced send would have typed into a box where typing
    /// denies the call. Now it is a permission: the command, the three
    /// choices with their kinds, the cursor's row; answered by arrows and
    /// Enter. The id stays while the cursor moves.
    #[test]
    fn omps_tool_approval_is_a_permission_answered_by_its_rows() {
        let raw = omp("tool-approval");
        let d = dialog(read_omp(&Screen::from_text(&raw)));
        assert_eq!((d.kind, d.title.as_str()), (DialogKind::Permission, "Allow tool: bash"));
        assert_eq!(d.subject, ["$ ls -1"]);
        assert_eq!(d.question, None);
        let shown: Vec<(&str, Option<OptionKind>)> = d.options.iter().map(|o| (o.label.as_str(), o.kind.clone())).collect();
        assert_eq!(shown, [("Approve", Some(OptionKind::AllowOnce)), ("Approve bash for this session", Some(OptionKind::AllowAlways)), ("Deny", Some(OptionKind::RejectOnce))]);
        assert_eq!((d.selected, d.confirm, d.answer_in_terminal), (Some(0), Confirm::Enter, None));
        assert!(d.answerable());
        let (subject, message) = d.request_parts();
        assert_eq!((subject.command.as_deref(), message.len()), (Some("ls -1"), 0));
        // Deny: the cursor two rows down, then Enter.
        assert_eq!(answer_steps(&d, 2), [AnswerStep::MoveTo(2), AnswerStep::Submit]);
        assert_eq!(arrows_for(&d, 0, 2), ["down", "down"]);
        // The cursor on Deny: the same dialog.
        let moved = dialog(read_omp(&Screen::from_text(&raw.replace("│ ❯ Approve  ", "│   Approve  ").replace("│   Deny  ", "│ ❯ Deny  "))));
        assert_eq!((moved.selected, moved.fingerprint()), (Some(2), d.fingerprint()));
        // A command on two rows is one command; another row is the message.
        let long = raw.replace("│ Command: ls -1   ", "│ Command: ls -1 --almost-all\n│   --sort=size   ").replace("│ ❯ Approve  ", "│ Reason: count them\n│ ❯ Approve  ");
        let d2 = dialog(read_omp(&Screen::from_text(&long)));
        assert_eq!((d2.subject.as_slice(), d2.question.as_deref()), (&["$ ls -1 --almost-all --sort=size".to_owned()][..], Some("Reason: count them")));
        // Without the cursor (not seen): read-only.
        let blind = dialog(read_omp(&Screen::from_text(&raw.replace("│ ❯ Approve  ", "│   Approve  ").replace(" ⠙ 6s > ", " ❓ 6s > "))));
        assert_eq!((blind.kind, blind.answer_in_terminal), (DialogKind::Permission, Some("selection_unreadable")));
    }
    /// omp 19.8.12's form of several questions (the shape seen in a test
    /// session, written down by hand): one field open at a time (its legend,
    /// radio rows and "Other" row), the others drawn as summaries (`✓
    /// question`, then its options in one row, the chosen one `✓`), the
    /// title counting the answered ones. Each field keeps its own options
    /// wherever the cursor is. Before, the dialog's identity took the open
    /// field's rows, so moving to another field made another request. Now
    /// it is one dialog while the form asks the same questions with the same
    /// options. Read-only (`multiple_questions`).
    #[test]
    fn omps_form_of_several_questions_is_one_dialog_whichever_field_is_open() {
        let first = dialog(read_omp(&Screen::from_text(&omp("ask-fields-first-open"))));
        let last = dialog(read_omp(&Screen::from_text(&omp("ask-fields-last-open"))));
        for d in [&first, &last] {
            assert_eq!((d.kind, d.answer_in_terminal), (DialogKind::Question, Some("multiple_questions")));
            let f = d.form.as_ref().unwrap();
            let fields: Vec<(&str, Vec<&str>)> = f.fields.iter().map(|fl| (fl.question.as_str(), fl.rows.iter().map(|r| d.options[*r].label.as_str()).collect())).collect();
            assert_eq!(fields, [("Choose a fruit", vec!["Apple", "Pear"]), ("Choose a drink", vec!["Tea", "Coffee"]), ("Choose a seat", vec!["Window", "Aisle"])]);
        }
        assert_eq!(first.fingerprint(), last.fingerprint());
        // Another question is another dialog.
        let other = dialog(read_omp(&Screen::from_text(&omp("ask-fields-last-open").replace("✓ Choose a drink ", "✓ Choose a juice "))));
        assert_ne!(other.fingerprint(), last.fingerprint());
    }
}
