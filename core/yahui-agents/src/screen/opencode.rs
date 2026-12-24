//! opencode's screen (written against opencode 2.4.2, checked on 2.5.1;
//! constructed-equivalent captures in `tests/fixtures/screens/opencode/`).
//!
//! opencode draws its input box as a run of rows that start with a heavy
//! bar `┃` and end with the row `╹▀▀▀…`; the last bar row is the status
//! line ("Build · GPT-6-Luna · Codex router · low": agent, model, provider,
//! model variant when one is chosen), the footer is under the box. The
//! transcript's user messages are bar blocks too, so only the run that ends
//! right above `╹` is the box (the lowest such run on the screen; nothing
//! under it is read).
//!
//! | Screen | Anchor (the lowest on the screen) |
//! | --- | --- |
//! | session, input box | the bar run above `╹▀▀▀`; a run row that ends with `┃` too is the slash (completion) menu |
//! | home (no session: after `/new`) | the box under the opencode logo (centred; at the left margin in a narrow pane) |
//! | picker or panel over the transcript (`/effort`, `/sessions`, `/fork`, `/models`, Ctrl+P, Status) | above the box, the panel's title row: the title and `esc` inside the panel's padding, whatever the transcript shows beside the panel |
//! | permission | no `╹` row; the last bar row holds the options and `⇆ select  enter confirm`; the title row `△ Permission required` |
//! | question | no `╹` row; the last bar row is `↑↓ select  enter submit  esc dismiss`, numbered options above it |
//! | question form (several questions, or several choices) | a tab line under the title ("Crust  Toppings  Submit", the tab shown bright, the others gray); the last bar row `⇆ tab  ↑↓ select  enter confirm  esc dismiss` (toggle, edit, submit); `… esc close` while the typed answer is edited |
//!
//! A dialog's key hints too wide for the pane are drawn over two bar rows,
//! each key over what it does (40 columns).
//!
//! The selection is drawn only with colours: the permission option under
//! the cursor has another background, the question option another
//! foreground. A text-only read cannot show it (`selection_unreadable`), and
//! a text-only read of a non-empty box is a draft (refusing is the safe
//! side). The empty box of a session shows nothing; the home screen's
//! placeholder ("Ask anything…") is gray.

use super::*;
use yahui_protocol::agent::{NotSentReason, Question};

const BAR: char = '┃';

/// The column of a row's leading bar and the text after it (`None`: the row
/// does not start with a bar).
fn bar(t: &str) -> Option<(usize, &str)> {
    let lead = t.chars().take_while(|c| *c == ' ').count();
    let rest = &t[lead..];
    let after = rest.strip_prefix(BAR)?;
    Some((lead, after))
}

/// The `╹▀▀▀…` row under the box.
fn box_bottom(t: &str) -> bool {
    let r = t.trim_start();
    r.starts_with('╹') && r.chars().filter(|c| *c == '▀').count() >= 20
}

/// A gray colour (r = g = b, mid-range): opencode's dimmed text.
fn gray(c: Color) -> bool {
    if c == BASIC | 90 || c == INDEXED | 8 || (c >= INDEXED | 240 && c <= INDEXED | 247) {
        return true;
    }
    if c > 0xff_ffff {
        return false;
    }
    let (r, g, b) = (c >> 16, (c >> 8) & 0xff, c & 0xff);
    r == g && g == b && (96..=176).contains(&r)
}

/// The rows of the input box above `╹`: (first row, status row, bottom
/// row, bar column). Found by its own shape, the lowest match on the
/// screen: a `╹▀▀▀…` row with a bar row (the status line) right above it.
/// What is drawn under it (the footer; on the home screen blank rows and a
/// version row at the very bottom, as many as the pane is taller than the
/// home) is not read. The transcript's user messages are bar blocks
/// without a `╹` row.
fn input_box(s: &Screen) -> Option<(usize, usize, usize, usize)> {
    let last = s.last_nonblank()?;
    (0..=last).rev().filter(|i| box_bottom(s.text(*i))).find_map(|bottom| {
        let status = bottom.checked_sub(1)?;
        let (col, _) = bar(s.text(status))?;
        let mut first = status;
        while first > 0 {
            match bar(s.text(first - 1)) {
                Some((c, _)) if c == col => first -= 1,
                _ => break,
            }
        }
        Some((first, status, bottom, col))
    })
}

/// The opencode logo (its block letters) above the box: the home screen.
fn logo_above(s: &Screen, first: usize) -> bool {
    (first.saturating_sub(12)..first).any(|i| s.text(i).contains("█▀▀█ █▀▀█ █▀▀█"))
}

/// A panel drawn over the transcript (a picker: `/effort`, `/sessions`,
/// Ctrl+P's command list; or Status) above the box: the box under it is
/// still drawn, but the panel takes the keys.
fn panel(s: &Screen, above: usize) -> bool {
    (0..above).any(|i| panel_title(s.text(i)))
}

/// A panel's title row (observed 2.4.2 and 2.5.1): inside the panel, the
/// title after its left padding (four blanks), the gap left over (the
/// narrower the pane, the shorter; at least two blanks), `esc`, then its
/// right padding (four blanks) or the row's end. The panel is centred over
/// the transcript, which stays drawn left and right of it, so only this
/// segment of the row is read, not a message's bar or text beside it.
fn panel_title(t: &str) -> bool {
    let c: Vec<char> = t.chars().collect();
    let blank = |from: usize, to: usize| (from..to).all(|k| c.get(k).is_none_or(|x| *x == ' '));
    (0..c.len().saturating_sub(2)).any(|e| {
        if c[e..e + 3] != ['e', 's', 'c'] || !blank(e + 3, e + 7) {
            return false;
        }
        let gap = c[..e].iter().rev().take_while(|x| **x == ' ').count();
        if gap < 2 || gap == e {
            return false;
        }
        // The title: words apart by single blanks, back to two blanks.
        let mut start = e - gap;
        while start > 0 && !(c[start - 1] == ' ' && (start < 2 || c[start - 2] == ' ')) {
            start -= 1;
        }
        start >= 4 && blank(start - 4, start)
    })
}

pub fn read(s: &Screen) -> ScreenState {
    if let Some((first, status, _bottom, _col)) = input_box(s) {
        if panel(s, first) {
            return ScreenState::Menu { menu: MenuKind::Picker, dismiss: None };
        }
        if logo_above(s, first) {
            return ScreenState::NoSession { view: "home" };
        }
        return box_state(s, first, status);
    }
    match dialog(s) {
        Some(d) => ScreenState::Dialog { dialog: d },
        None => ScreenState::Unknown { why: "no_input_box_or_dialog" },
    }
}

/// opencode's screens while it starts (2.4.2, observed in test sessions):
/// it opens on its home screen (the box under the logo, no session until
/// the first message), with no folder trust, sign-in or setup screen (an
/// empty home uses its free model). The home's box is `ready`: a message
/// typed there starts the session. Its gray placeholder is empty on a
/// styled read; a text-only read cannot tell it from a draft
/// (`Unreadable`).
pub fn launch(s: &Screen) -> crate::launch::LaunchScreen {
    use crate::launch::{self as l, LaunchScreen};
    if let Some((first, status, _bottom, _col)) = input_box(s) {
        if logo_above(s, first) && !panel(s, first) {
            return match box_state(s, first, status) {
                ScreenState::Input { input: InputBox::Draft } if !s.styled => LaunchScreen::Ready { input: Some(InputBox::Unreadable), dismiss: None },
                ScreenState::Input { input } => LaunchScreen::Ready { input: Some(input), dismiss: None },
                ScreenState::Menu { dismiss, .. } => LaunchScreen::Ready { input: None, dismiss },
                _ => LaunchScreen::Ready { input: None, dismiss: None },
            };
        }
    }
    l::from_reader(s, read(s))
}

/// The box's rows `first..status`: the slash menu, or empty or a draft.
fn box_state(s: &Screen, first: usize, status: usize) -> ScreenState {
    let rows: Vec<usize> = (first..status).collect();
    // The slash (or `@` completion) menu is drawn inside the box: its
    // rows end with a bar of their own.
    if rows.iter().any(|i| s.text(*i).trim_end().ends_with(BAR) && s.text(*i).matches(BAR).count() >= 2) {
        return ScreenState::Menu { menu: MenuKind::Slash, dismiss: None };
    }
    let mut any = false;
    let mut all_gray = true;
    for i in &rows {
        let row = &s.rows[*i];
        let Some((c, after)) = bar(&row.text) else { continue };
        if after.trim().is_empty() {
            continue;
        }
        any = true;
        let start = c + 1;
        for (k, ch) in row.text.chars().enumerate().skip(start) {
            if ch.is_whitespace() {
                continue;
            }
            match row.fg(k) {
                Some(f) if gray(f) => {}
                _ => all_gray = false,
            }
        }
    }
    let input = if !any {
        InputBox::Empty
    } else if s.styled && all_gray {
        // The placeholder (drawn gray).
        InputBox::Empty
    } else {
        InputBox::Draft
    };
    ScreenState::Input { input }
}

/// A dialog's key hints (a permission's options and `⇆ select  enter
/// confirm`; a question's `… enter submit  esc dismiss`, `… esc close`
/// while its answer is typed).
fn dialog_hint(t: &str) -> bool {
    (t.contains("⇆ select") && t.contains("enter confirm")) || (t.contains("enter ") && (t.contains("esc dismiss") || t.contains("esc close")))
}

/// The parts of row text `t` from char index `from` on, split at runs of
/// two or more blanks: (char index, text).
fn cells(t: &str, from: usize) -> Vec<(usize, String)> {
    let chars: Vec<char> = t.chars().collect();
    let mut out = Vec::new();
    let mut k = from;
    while k < chars.len() {
        if chars[k] == ' ' {
            k += 1;
            continue;
        }
        let start = k;
        while k < chars.len() && !(chars[k] == ' ' && chars.get(k + 1).is_none_or(|c| *c == ' ')) {
            k += 1;
        }
        out.push((start, chars[start..k].iter().collect()));
    }
    out
}

/// A dialog's key hints ending at bar row `i`: (their first row, their
/// text). One row; or, where the pane is too narrow for them on one row,
/// two: the keys, and under each key what it does ("⇆    ↑↓" over
/// "tab  select" reads "⇆ tab  ↑↓ select"; observed 2.5.1 at 40 columns).
fn hint(s: &Screen, i: usize) -> Option<(usize, String)> {
    let (col, after) = bar(s.text(i))?;
    if dialog_hint(after) {
        return Some((i, after.to_owned()));
    }
    let up = i.checked_sub(1)?;
    bar(s.text(up)).filter(|(c, _)| *c == col)?;
    let (keys, words) = (cells(s.text(up), col + 1), cells(s.text(i), col + 1));
    if words.is_empty() || !words.iter().all(|(w, _)| keys.iter().any(|(k, _)| k == w)) {
        return None;
    }
    let joined: Vec<String> = keys
        .iter()
        .map(|(k, key)| match words.iter().find(|(w, _)| w == k) {
            Some((_, word)) => format!("{key} {word}"),
            None => key.clone(),
        })
        .collect();
    let t = joined.join("  ");
    dialog_hint(&t).then_some((up, t))
}

/// The bar rows of a dialog drawn where the box was: the block that ends
/// with the lowest key hints on the screen (read only without an input
/// box, so the whole screen is live; the footer and anything else under it
/// are not read): its first row, the hints' first and last rows, and the
/// hints' text.
fn bottom_block(s: &Screen) -> Option<(usize, usize, usize, String)> {
    let end = s.lowest_from(0, |i| hint(s, i).is_some())?;
    let (top, text) = hint(s, end)?;
    let (col, _) = bar(s.text(end))?;
    let mut first = top;
    while first > 0 {
        match bar(s.text(first - 1)) {
            Some((c, _)) if c == col => first -= 1,
            _ => break,
        }
    }
    Some((first, top, end, text))
}

/// The row's text after the bar, trimmed.
fn content(s: &Screen, i: usize) -> String {
    bar(s.text(i)).map(|(_, a)| a.trim().to_owned()).unwrap_or_default()
}

fn dialog(s: &Screen) -> Option<Dialog> {
    let (first, top, end, hint) = bottom_block(s)?;
    if hint.contains("⇆ select") && hint.contains("enter confirm") {
        // A permission's options are on its hint row (on two rows: not observed).
        return if top == end { permission(s, first, end) } else { None };
    }
    question(s, first, top, &hint)
}

/// The tab line of a question form: the tabs (split at runs of two
/// spaces) and the one shown: the only one not drawn gray (`None` without
/// styles).
fn tab_line(s: &Screen, i: usize) -> (Vec<String>, Option<usize>) {
    let row = &s.rows[i];
    let Some(bar) = row.text.chars().position(|c| c == BAR) else { return (Vec::new(), None) };
    let (starts, tabs): (Vec<usize>, Vec<String>) = cells(&row.text, bar + 1).into_iter().unzip();
    let bright: Vec<usize> = starts.iter().enumerate().filter(|(_, c)| row.fg(**c).is_some_and(|f| !gray(f))).map(|(n, _)| n).collect();
    let active = match bright.as_slice() {
        [a] if s.styled => Some(*a),
        _ => None,
    };
    (tabs, active)
}

/// The custom row's placeholder (and label while it holds no text).
const CUSTOM: &str = "Type your own answer";

/// Character index of `needle` in `hay` (by chars).
fn char_index(hay: &str, byte: usize) -> usize {
    hay[..byte].chars().count()
}

fn permission(s: &Screen, first: usize, end: usize) -> Option<Dialog> {
    let title_row = (first..end).find(|i| content(s, *i).contains("Permission required"))?;
    let title = content(s, title_row).trim_start_matches('△').trim().to_owned();
    let subject: Vec<String> = (title_row + 1..end).map(|i| content(s, i)).filter(|t| !t.is_empty()).take(8).collect();
    let row = &s.rows[end];
    let (col, after) = bar(&row.text)?;
    // Options, then the key hints, separated by runs of spaces.
    let base = row.text.len() - after.len();
    let mut tokens: Vec<(usize, String)> = Vec::new();
    let mut i = 0;
    let bytes = after.as_bytes();
    while i < after.len() {
        if bytes[i] == b' ' {
            i += 1;
            continue;
        }
        let start = i;
        let j = after[i..].find("  ").map_or(after.len(), |k| i + k);
        tokens.push((base + start, after[start..j].trim().to_owned()));
        i = j;
    }
    let hint_at = tokens.iter().position(|(_, t)| t.starts_with("ctrl+") || t.starts_with('⇆') || t.starts_with("enter "))?;
    let opts: Vec<(usize, String)> = tokens[..hint_at].to_vec();
    if opts.is_empty() {
        return None;
    }
    let _ = col;
    let reference = row.bg(char_index(&row.text, tokens[hint_at].0));
    let selected = match reference {
        Some(r) => {
            let differ: Vec<usize> = opts
                .iter()
                .enumerate()
                .filter(|(_, (b, _))| row.bg(char_index(&row.text, *b)).is_some_and(|x| x != r))
                .map(|(k, _)| k)
                .collect();
            (differ.len() == 1).then(|| differ[0])
        }
        None => None,
    };
    Some(Dialog {
        requester: None,
        kind: DialogKind::Permission,
        title,
        question: None,
        subject,
        options: opts
            .into_iter()
            .map(|(_, label)| ShownOption { label, digit: None, key: None, description: None, takes_text: false, ends_agent: false, ..Default::default() })
            .collect(),
        selected,
        chosen: None,
        on_submit: false,
        confirm: Confirm::Enter,
        horizontal: true,
        // No Esc on the prompt's hint row; Reject is an option.
        esc: EscMeaning::Unknown,
        progress: None,
        answer_in_terminal: if selected.is_none() { Some("selection_unreadable") } else { None },
        opens_with: None,
        input_below: None,
        pages: None,
        form: None,
        ends: None,
    })
}

/// A numbered option row's text after the bar: (digit, label, char index of
/// the digit in the row).
fn numbered(s: &Screen, i: usize) -> Option<(u32, String, usize)> {
    let t = s.text(i);
    let (col, after) = bar(t)?;
    let lead = after.chars().take_while(|c| *c == ' ').count();
    if lead > 3 {
        return None;
    }
    let r = after.trim_start();
    let dot = r.find(". ")?;
    let n: u32 = r[..dot].parse().ok()?;
    Some((n, r[dot + 2..].trim().to_owned(), col + 1 + lead))
}

/// A question, or a question form's page (observed on opencode 2.4.2, and
/// 2.5.1, also at 40 columns): one question that takes one choice has no
/// tab line and Enter on a choice answers it; any other has a tab line,
/// one tab per question ([`ask`]: the shown tab's question with
/// "[ ]"/"[✓]" ticks for several choices, "label ✓" for the choice made)
/// and the Submit tab, a review ("Header: answer" rows). The last option
/// is always the custom row ("Type your own answer", or the text typed
/// into it); while it is edited the hint ends "esc close". `end`: the
/// first row of the hints, `hint` their text.
fn question(s: &Screen, first: usize, end: usize, hint: &str) -> Option<Dialog> {
    let title_row = (first..end).find(|i| matches!(content(s, *i).as_str(), "Questions" | "Question"))?;
    let title = content(s, title_row);
    let tabbed = hint.contains('⇆');
    let editing = hint.contains("esc close");
    let mut body = title_row + 1;
    let (mut tabs, mut active) = (Vec::new(), None);
    if tabbed {
        let tr = (title_row + 1..end).find(|i| !content(s, *i).is_empty())?;
        (tabs, active) = tab_line(s, tr);
        if tabs.last().map(String::as_str) != Some("Submit") {
            // Not a tab line ending with the Submit tab (not observed):
            // where the form is stays unread.
            active = None;
        }
        body = tr + 1;
    }
    let count = if tabbed { tabs.len().saturating_sub(1).max(1) } else { 1 };
    if tabbed && active.is_some_and(|a| a + 1 == tabs.len()) {
        return Some(review(s, title, &tabs, body, end, count));
    }
    let opt_rows: Vec<usize> = (body..end).filter(|i| numbered(s, *i).is_some()).collect();
    let first_opt = *opt_rows.first()?;
    let question: Vec<String> = (body..first_opt).map(|i| content(s, i)).filter(|t| !t.is_empty()).collect();
    let mut options = Vec::new();
    let mut digit_fg = Vec::new();
    for (k, i) in opt_rows.iter().enumerate() {
        let (n, label, at) = numbered(s, *i)?;
        let next = opt_rows.get(k + 1).copied().unwrap_or(end);
        let desc: Vec<String> = (*i + 1..next).map(|r| content(s, r)).filter(|t| !t.is_empty()).collect();
        let takes_text = label.eq_ignore_ascii_case("Type your own answer");
        digit_fg.push(s.rows[*i].fg(at));
        options.push(ShownOption {
            label,
            digit: Some(n),
            key: None,
            description: (!desc.is_empty()).then(|| desc.join(" ")),
            takes_text,
            ends_agent: false,
            ..Default::default()
        });
    }
    // The option under the cursor has its number in another colour than
    // all the others.
    let selected = if digit_fg.iter().all(Option::is_some) && digit_fg.len() >= 2 {
        let fgs: Vec<Color> = digit_fg.iter().map(|c| c.unwrap()).collect();
        let odd: Vec<usize> = (0..fgs.len()).filter(|k| fgs.iter().filter(|x| **x == fgs[*k]).count() == 1).collect();
        match odd.as_slice() {
            [k] if fgs.iter().filter(|x| **x != fgs[*k]).all(|x| gray(*x)) => Some(*k),
            _ => None,
        }
    } else {
        None
    };
    let place = if tabbed { active.map(ask::Place::Question) } else { Some(ask::Place::Question(0)) };
    let mut f = ask::Form::new(ask::FormAgent::Opencode, place, count, options.len());
    let last = options.len() - 1;
    for (i, o) in options.iter_mut().enumerate() {
        let l = o.label.clone();
        let (tick, rest) = if let Some(r) = l.strip_prefix("[ ] ") {
            (Some(false), r.to_owned())
        } else if let Some(r) = l.strip_prefix("[✓] ").or_else(|| l.strip_prefix("[x] ")) {
            (Some(true), r.to_owned())
        } else {
            (None, l.clone())
        };
        // A choice made shows "label ✓" (the custom row's text "text✓").
        let (chosen, rest) = match rest.strip_suffix('✓') {
            Some(r) if tick.is_none() => (true, r.trim_end().to_owned()),
            _ => (false, rest),
        };
        f.multi |= tick.is_some();
        f.marks[i] = tick.unwrap_or(chosen);
        if i == last {
            // The custom row: its text wraps onto the rows under it.
            let text = match &o.description {
                Some(more) => format!("{rest} {more}"),
                None => rest.clone(),
            };
            let typed = (text != CUSTOM).then_some(text);
            if editing {
                f.entry = Some(typed.unwrap_or_default());
            } else {
                f.texts[i] = typed;
            }
            o.takes_text = true;
            o.description = None;
        }
        o.label = rest;
    }
    f.write_in = Some(last);
    // One question without tabs: Enter answers ("enter submit").
    f.sends = !tabbed;
    let answer_in_terminal = selected.is_none().then_some("selection_unreadable");
    Some(Dialog {
        requester: None,
        kind: DialogKind::Question,
        title,
        question: (!question.is_empty()).then(|| question.join(" ")),
        subject: Vec::new(),
        options,
        selected,
        chosen: None,
        on_submit: false,
        confirm: Confirm::Enter,
        horizontal: false,
        // "esc dismiss": what dismissing does to the turn was not observed.
        esc: EscMeaning::Unknown,
        progress: None,
        answer_in_terminal,
        opens_with: None,
        input_below: None,
        pages: None,
        form: Some(f),
        ends: None,
    })
}

/// A question form's Submit tab: "Header: answer" for each question (a
/// long answer wraps onto the next rows), then "enter submit".
fn review(s: &Screen, title: String, tabs: &[String], body: usize, end: usize, count: usize) -> Dialog {
    let names = &tabs[..tabs.len() - 1];
    let mut rows: Vec<ReviewRow> = Vec::new();
    for i in body..end {
        let t = content(s, i);
        if t.is_empty() {
            continue;
        }
        match names.iter().find_map(|n| t.strip_prefix(&format!("{n}: ")).map(|a| (n, a))) {
            Some((n, a)) => rows.push(ReviewRow { question: n.clone(), answer: a.trim().to_owned() }),
            None => match rows.last_mut() {
                Some(r) => {
                    r.answer.push(' ');
                    r.answer.push_str(&t);
                }
                None => {}
            },
        }
    }
    let mut f = ask::Form::new(ask::FormAgent::Opencode, Some(ask::Place::Review), count, 0);
    f.review = rows;
    f.sends = true;
    Dialog {
        requester: None,
        kind: DialogKind::Question,
        title,
        question: None,
        subject: Vec::new(),
        options: Vec::new(),
        selected: None,
        chosen: None,
        on_submit: false,
        confirm: Confirm::Enter,
        horizontal: false,
        esc: EscMeaning::Unknown,
        progress: Some("Submit".into()),
        // The answers were chosen in the terminal: sent there.
        answer_in_terminal: Some("multiple_questions"),
        opens_with: None,
        input_below: None,
        pages: None,
        form: Some(f),
        ends: None,
    }
}

/// The model variant (effort) the status line shows (opencode 2.4.2:
/// "Build · GPT-6-Luna · Codex router · low"; newer opencode draws the
/// provider without a separator, may add a speed ("· fast") and a usage
/// limit, and drops the agent and provider when narrow). The variant is read
/// by what it is: the one part after the agent that is an effort word (a
/// common level or a listed effort choice). A custom variant name, or two
/// such parts, read as nothing: the record's variant is shown instead.
pub fn status_line(s: &Screen, known: &Known) -> Vec<(SettingCategory, String)> {
    let Some((_, status, _, _)) = input_box(s) else { return Vec::new() };
    let t = content(s, status);
    let mut found: Vec<&str> = t.split(" · ").map(str::trim).skip(1).map(|p| p.split("  ").next().unwrap_or("").trim()).filter(|p| known.is_effort(p)).collect();
    found.dedup();
    match found.as_slice() {
        [v] => vec![(SettingCategory::Effort, (*v).to_owned())],
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grays() {
        assert!(gray(0x808080));
        assert!(!gray(0xffffff));
        assert!(!gray(0x7699fe));
        assert!(!gray(DEFAULT));
        assert!(gray(INDEXED | 8));
    }
}

/// The keys that answer question `k` of opencode's question form (shown
/// now as `d`) with `wants[k]` ([`ask`]; observed with 2.4.2, one
/// question and three):
///
/// - one question that takes one choice (no tabs): Enter on a choice sends
///   it; Enter on the custom row opens its editor, a paste goes into it,
///   Enter sends the text;
/// - with tabs, a question that takes one choice: Enter on a choice picks
///   it and shows the next tab; the custom row as above, Enter in the
///   editor picks the text and moves on;
/// - with tabs, several choices: Enter toggles the option under the cursor
///   ("[✓]"); in the editor (the custom row ticks itself) Enter is "done"
///   and the row keeps the text, ticked; Tab shows the next tab;
/// - the Submit tab lists "Header: answer" for every question; Enter there
///   sends them (checked against the walk's answers first).
///
/// Esc dismisses the whole form (the tool fails): never pressed; letters
/// typed on the custom row go into it and a paste anywhere in the list
/// jumps to it: nothing but arrows, Enter, Tab and a paste into the open
/// editor is sent. A question already holding typed text is left to the
/// terminal.
pub(crate) fn plan(k: usize, qs: &[Question], wants: &[ask::Want], d: &Dialog, f: &ask::Form) -> Result<Vec<ask::Step>, (NotSentReason, &'static str)> {
    use ask::{Place, Step, Then};
    let _ = d;
    let at = Place::Question(k);
    let (q, want) = (&qs[k], &wants[k]);
    let n = q.options.len();
    let Some(w) = f.write_in.filter(|w| *w == n) else {
        return Err((NotSentReason::AnswerInTerminal, "the question's custom row is not where Yahui expects it; answer in the terminal"));
    };
    if f.entry.is_some() || f.texts.get(w).is_some_and(Option::is_some) {
        return Err((NotSentReason::AnswerInTerminal, "the question already holds a typed answer; finish in the terminal"));
    }
    let next = if k + 1 < qs.len() { Place::Question(k + 1) } else { Place::Review };
    let type_text = |steps: &mut Vec<Step>, t: &String| {
        steps.push(Step::Cursor { at, row: w });
        steps.push(Step::Key { at, key: "enter", then: Then::EntryOpen });
        steps.push(Step::Type { at, text: t.clone(), then: Then::Entry(t.clone()) });
    };
    let mut steps = Vec::new();
    if f.sends {
        // One question, no tabs.
        match (want.choices.as_slice(), &want.text) {
            ([i], None) => steps.push(Step::Cursor { at, row: *i }),
            ([], Some(t)) => type_text(&mut steps, t),
            _ => return Err((NotSentReason::OptionGone, "a question takes one of its options or text")),
        }
        steps.push(Step::Send { at, key: "enter" });
        return Ok(steps);
    }
    if f.multi {
        steps.extend(ask::reconcile(at, f, (0..n).map(|r| (r, want.choices.contains(&r))), "enter"));
        if let Some(t) = &want.text {
            type_text(&mut steps, t);
            steps.push(Step::Key { at, key: "enter", then: Then::Holds { row: w, text: t.clone(), marked: true } });
        }
        steps.push(Step::Key { at, key: "tab", then: Then::Arrive(next) });
    } else {
        match (want.choices.as_slice(), &want.text) {
            ([i], None) => steps.push(Step::Cursor { at, row: *i }),
            ([], Some(t)) => type_text(&mut steps, t),
            _ => return Err((NotSentReason::OptionGone, "a question takes one of its options or text")),
        }
        steps.push(Step::Key { at, key: "enter", then: Then::Arrive(next) });
    }
    if next == Place::Review {
        steps.push(Step::Send { at: Place::Review, key: "enter" });
    }
    Ok(steps)
}
