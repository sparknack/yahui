//! Model and effort pickers: read from the screen and walked with keys, for
//! the agents whose only way to switch a setting for one session (or at
//! all, without a restart) is their own picker: Claude Code's `/model` and
//! `/effort` (applied with `s`, this session only) and agy's `/model` and
//! `/effort` (applied with Enter, which agy also saves as its default).
//!
//! A walk is a step function and presses nothing itself: the source types
//! the picker's command, reads the screen after every step and hands it to
//! [`SettingWalk::next`]. Each step is checked on the next screen before the
//! one after it: an arrow must move the selection by one row or one effort
//! level, and the row the walk lands on must be the target's. Anything else
//! leaves the picker with the agent's cancel key (Esc), one press at a time,
//! and ends with the reason the protocol names
//! ([`SettingNotApplied`]). Esc is pressed only while the walk sees its
//! picker on the screen: on a working agent's input box it would stop the
//! turn.

use super::{Screen, ScreenState};
use yahui_protocol::agent::SettingNotApplied;

/// The value a walk sets: one option of the agent's setting choices.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Target {
    pub value: String,
    /// A model's place in the agent's catalog (0 = first): Claude Code's
    /// picker lists the catalog in the same order.
    pub index: Option<usize>,
    pub label: Option<String>,
    pub description: Option<String>,
    /// The efforts this model takes (`SettingOption.efforts`).
    pub efforts: Option<Vec<String>>,
}

/// One step of a picker walk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingMove {
    /// Press these keys (backend key names), read the screen, ask again.
    Keys(Vec<&'static str>),
    /// Type this text where the cursor is (a picker's search box) as
    /// literal characters, never as a paste: agy's search box ignores a
    /// bracketed paste. Read the screen, ask again.
    Type(String),
    /// The screen still shows what it showed after the last step: read it
    /// again; after the caller's wait, [`SettingWalk::stalled`].
    Again,
    /// The key that applies the value was pressed and the picker closed.
    Applied,
    /// Nothing was changed (the picker was left, or never opened).
    Stop(SettingNotApplied, &'static str),
}

/// A picker walk ([`SettingMove`]).
pub trait SettingWalk: Send {
    /// The next step, given the screen as read now (after the last step).
    fn next(&mut self, s: &Screen) -> SettingMove;
    /// The screen stayed as it was after the last step for the caller's
    /// wait: leave the picker if it is shown, else stop.
    fn stalled(&mut self, s: &Screen) -> SettingMove;
}

// ---------------------------------------------------------------------------
// What a picker shows

/// One row of a model picker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickerRow {
    /// Claude Code numbers its rows (`2.`); agy does not.
    pub number: Option<usize>,
    /// The model's name as the row shows it (Claude Code: the catalog's
    /// display name; agy: the model id, or a built-in model's name).
    pub label: String,
    pub description: Option<String>,
    /// The agent marks it as the model in use (`✔`, `(current · …)`).
    pub current: bool,
}

/// A model picker as shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelPicker {
    pub rows: Vec<PickerRow>,
    /// Index into `rows` of the row under the cursor.
    pub cursor: Option<usize>,
    /// Claude Code: the effort the picker would apply with the cursor's
    /// model (its effort row), as an effort word.
    pub effort: Option<String>,
    /// agy: the search box's text.
    pub search: Option<String>,
    /// The footer names the key the walk applies with (Claude Code: `s`,
    /// this session only; agy: Enter).
    pub applies: bool,
    /// agy: Esc clears the search first (the footer says `esc Clear
    /// search`); a second Esc leaves the picker.
    pub searching: bool,
    /// Claude Code: the picker's search field has the focus, not the list
    /// (a scrolling catalog's first frame: the footer is `↓ to navigate ·
    /// Enter to save · Esc to cancel`, without `s`). ↓ gives the list the
    /// focus, on the row the cursor was on.
    pub search_focused: bool,
}

/// An effort slider as shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slider {
    /// The levels under the slider, as effort words, in their order.
    pub levels: Vec<String>,
    /// Index into `levels` of the selected one.
    pub at: Option<usize>,
    /// The footer names the key the walk applies with.
    pub applies: bool,
}

/// An effort level as a picker words it (`Low`, `Medium`, `XHigh`), as the
/// agents' effort values are written (`low`, `medium`, `xhigh`).
pub fn effort_word(s: &str) -> String {
    let w: String = s.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase();
    match w.as_str() {
        "extrahigh" => "xhigh".into(),
        "maximum" => "max".into(),
        _ => w,
    }
}

/// A row's text split at runs of two or more spaces.
fn columns(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut spaces = 0;
    for c in s.trim().chars() {
        if c == ' ' {
            spaces += 1;
            continue;
        }
        if spaces >= 2 && !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        } else if spaces == 1 {
            cur.push(' ');
        }
        spaces = 0;
        cur.push(c);
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// The words of a row with the column each starts at (in chars).
fn words_at(s: &str) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let mut cur: Option<(usize, String)> = None;
    for (i, c) in s.chars().enumerate() {
        if c.is_whitespace() {
            if let Some(w) = cur.take() {
                out.push(w);
            }
        } else {
            cur.get_or_insert_with(|| (i, String::new())).1.push(c);
        }
    }
    out.extend(cur);
    out
}

fn squash(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Whether a picker row's description is the catalog's: equal, or cut at
/// the pane's edge (with or without `…`) where the catalog's goes on.
fn same_description(shown: Option<&str>, want: Option<&str>) -> bool {
    let shown = squash(shown.unwrap_or(""));
    let want = squash(want.unwrap_or(""));
    if shown == want {
        return true;
    }
    let stem = shown.trim_end_matches('…').trim_end();
    !stem.is_empty() && want.starts_with(stem)
}

/// The row number and the rest of `N. rest`.
fn numbered(s: &str) -> Option<(usize, &str)> {
    let (n, rest) = s.split_once(". ")?;
    if n.is_empty() || !n.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    Some((n.parse().ok()?, rest))
}

/// Claude Code's effort row under its model picker: `○ Low effort ←/→ to
/// adjust`, `◐ Medium effort (default) ←/→ to adjust`.
fn claude_effort_row(t: &str) -> Option<String> {
    let (head, _) = t.split_once("←/→")?;
    let head = head.trim_end();
    let head = head.strip_suffix("(default)").unwrap_or(head).trim_end();
    let word = head.strip_suffix("effort")?;
    let word = word.trim_start_matches(|c: char| !c.is_alphanumeric()).trim();
    (!word.is_empty()).then(|| effort_word(word))
}

/// The footer row a Claude Code picker ends with (`… Esc to cancel`; from
/// 2.1.341 in lower case, `… enter to save · esc to cancel`: compared
/// without case): the lowest on the screen, whatever is drawn under it;
/// none while the input box is drawn (a picker replaces it).
fn claude_footer(s: &Screen) -> Option<usize> {
    if super::claude::box_drawn(s) {
        return None;
    }
    s.lowest_from(0, |i| s.text(i).to_lowercase().contains("esc to cancel"))
}

/// Claude Code's `/model` picker (2.1.332): a `Select model` title, rows
/// `N. <display name>[ ✔]  <description>` with `❯` at the cursor, the
/// cursor model's effort row, and the footer `… s to use this session only
/// · Enter to save · Esc to cancel` ([`claude_footer`]). A catalog too long for
/// the pane (2.1.337) adds a `⌕ Search models…` field over the rows, which
/// scroll (`↑ 22 more`), and opens with the field focused: its footer is
/// `↓ to navigate · Enter to save · Esc to cancel` until ↓ gives the list
/// the focus. 2.1.346 draws the same picker with its footer in lower case
/// (`↓ to navigate · enter to save · esc to cancel`, then `↑/↓ to navigate
/// · s to use this session only · / to search · enter to save · esc to
/// cancel`).
pub fn claude_model_picker(s: &Screen) -> Option<ModelPicker> {
    let last = claude_footer(s)?;
    let foot = s.text(last);
    let title = (0..last).rev().find(|&i| s.text(i).trim() == "Select model")?;
    let (mut rows, mut cursor, mut effort) = (Vec::new(), None, None);
    for i in title + 1..last {
        let t = s.text(i).trim_start();
        if t.is_empty() {
            continue;
        }
        if let Some(e) = claude_effort_row(t) {
            effort = Some(e);
            continue;
        }
        let (mark, rest) = match t.strip_prefix('❯') {
            Some(r) => (true, r.trim_start()),
            None => (false, t),
        };
        let Some((number, body)) = numbered(rest) else {
            // A description wrapped onto the next row (under its column);
            // `↓ N more` while the list scrolls is not one.
            let last: Option<&mut PickerRow> = rows.last_mut();
            if let Some(r) = last.filter(|_| !mark && !t.starts_with(['↓', '↑'])) {
                let d = &mut r.description;
                *d = Some(match d.take() {
                    Some(d) => format!("{d} {t}"),
                    None => t.to_owned(),
                });
            }
            continue;
        };
        let mut cols = columns(body);
        if cols.is_empty() {
            continue;
        }
        let mut current = false;
        if cols.get(1).is_some_and(|c| c == "✔") {
            cols.remove(1);
            current = true;
        }
        let first = cols.remove(0);
        let label = match first.strip_suffix('✔') {
            Some(l) => {
                current = true;
                l.trim_end().to_owned()
            }
            None => first,
        };
        if mark {
            cursor = Some(rows.len());
        }
        rows.push(PickerRow { number: Some(number), label, description: (!cols.is_empty()).then(|| cols.join(" ")), current });
    }
    if rows.is_empty() {
        return None;
    }
    Some(ModelPicker {
        rows,
        cursor,
        effort,
        search: None,
        applies: foot.contains("s to use this session only"),
        searching: false,
        search_focused: foot.trim_start().starts_with("↓ to navigate"),
    })
}

/// Claude Code's `/effort` slider (2.1.332): an `Effort` title, a rule
/// with `▲` under the selected level, the levels' row under it, and the
/// footer `←/→ to adjust · s to use this session only · Enter to save · Esc
/// to cancel` (2.1.346: `… enter to save · esc to cancel`). The selected
/// level is the one whose word is centred nearest the `▲`; words beyond the
/// rule's ends (`Tab to toggle`) are not levels.
pub fn claude_effort_picker(s: &Screen) -> Option<Slider> {
    let last = claude_footer(s)?;
    let foot = s.text(last);
    let title = (0..last).rev().find(|&i| s.text(i).trim() == "Effort")?;
    let mark = (title + 1..last).find(|&i| s.text(i).contains('▲'))?;
    let line: Vec<char> = s.text(mark).chars().collect();
    let col = line.iter().position(|&c| c == '▲')?;
    let on_rule = |c: char| c == '─' || c == '▲';
    let from = line.iter().position(|&c| on_rule(c))?;
    let to = line.iter().rposition(|&c| on_rule(c))?;
    let labels = (mark + 1..last).find(|&i| !s.rows[i].is_blank())?;
    let words: Vec<(usize, String)> =
        words_at(s.text(labels)).into_iter().filter(|(at, w)| *at + 1 >= from && *at <= to + 1 && w.chars().all(|c| c.is_alphanumeric())).collect();
    if words.is_empty() {
        return None;
    }
    let centre = |(at, w): &(usize, String)| *at as f64 + (w.chars().count() as f64 - 1.0) / 2.0;
    let at = (0..words.len()).min_by(|&a, &b| {
        let (da, db) = ((centre(&words[a]) - col as f64).abs(), (centre(&words[b]) - col as f64).abs());
        da.total_cmp(&db)
    });
    Some(Slider { levels: words.iter().map(|(_, w)| effort_word(w)).collect(), at, applies: foot.contains("s to use this session only") })
}

/// Claude Code's cached-context confirmation after `s` (2.1.337: "Switch
/// model?", "Change effort level?"; read by [`super::claude::read`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwitchConfirm {
    /// What its Yes row names: `Yes, switch to <model or level>`.
    pub to: String,
    /// The cursor is on Yes.
    pub on_yes: bool,
}

pub fn claude_switch_confirm(s: &Screen) -> Option<SwitchConfirm> {
    let ScreenState::Dialog { dialog } = super::claude::read(s) else { return None };
    if !super::claude::SWITCH_CONFIRM_TITLES.contains(&dialog.title.as_str()) {
        return None;
    }
    let to = dialog.options.first()?.label.strip_prefix(super::claude::SWITCH_CONFIRM_YES)?.trim().to_owned();
    Some(SwitchConfirm { to, on_yes: dialog.selected == Some(0) })
}

/// The row of agy's key hint (`Keyboard: …`) under a picker titled
/// `title`, and the title's row.
fn agy_picker_rows(s: &Screen, title: &str) -> Option<(usize, usize)> {
    let t = (0..s.rows.len()).rev().find(|&i| s.text(i).trim() == title)?;
    let keys = (t + 1..s.rows.len()).find(|&i| s.text(i).trim_start().starts_with("Keyboard:"))?;
    Some((t, keys))
}

/// An agy effort slider between rows `from` and `to`: `◂ ●━━◉──○ ▸` (the
/// selected level `◉`, the ones before it `●`, after it `○`) over a row of
/// level words, one per mark.
fn agy_slider(s: &Screen, from: usize, to: usize) -> Option<(Vec<String>, Option<usize>)> {
    let row = (from..to).find(|&i| s.text(i).contains('◂') && s.text(i).contains('▸'))?;
    let marks: Vec<char> = s.text(row).chars().filter(|c| matches!(c, '●' | '◉' | '○')).collect();
    let words_row = (row + 1..to).find(|&i| !s.rows[i].is_blank())?;
    let levels: Vec<String> = s.text(words_row).split_whitespace().map(effort_word).collect();
    if marks.is_empty() || marks.len() != levels.len() {
        return None;
    }
    Some((levels, marks.iter().position(|&c| c == '◉')))
}

/// agy's `/model` picker (1.5.26): `Switch Model`, a `Search:` row, rows
/// `<id>  [(current · <window>)]  <description>` (a built-in model: its
/// name alone, and under the cursor an effort slider) with `> ` at the
/// cursor, a `[a-b of n items]` row while it scrolls, and the key hint
/// `Keyboard: ↑/↓ Navigate  …  enter Select  esc Go Back` (`esc Clear
/// search` while the search box holds text).
pub fn agy_model_picker(s: &Screen) -> Option<ModelPicker> {
    let (title, keys) = agy_picker_rows(s, "Switch Model")?;
    let hint = s.text(keys);
    let search_row = (title + 1..keys).find(|&i| s.text(i).trim_start().starts_with("Search:"))?;
    let search = s.text(search_row).trim_start().trim_start_matches("Search:").trim().to_owned();
    let (mut rows, mut cursor) = (Vec::new(), None);
    for i in search_row + 1..keys {
        let t = s.text(i);
        let (mark, body) = if let Some(b) = t.strip_prefix("> ") {
            (true, b)
        } else if let Some(b) = t.strip_prefix("  ").filter(|b| !b.starts_with(' ')) {
            (false, b)
        } else {
            continue;
        };
        let body = body.trim();
        if body.is_empty() || body.starts_with('─') || body.starts_with('[') || body.contains('◂') {
            continue;
        }
        let cols = columns(body);
        let current = cols.iter().any(|c| c.starts_with("(current"));
        let mut rest = cols.into_iter().filter(|c| !c.starts_with("(current"));
        let Some(label) = rest.next() else { continue };
        let description: Vec<String> = rest.collect();
        if mark {
            cursor = Some(rows.len());
        }
        rows.push(PickerRow { number: None, label, description: (!description.is_empty()).then(|| description.join(" ")), current });
    }
    Some(ModelPicker {
        rows,
        cursor,
        effort: None,
        search: Some(search),
        applies: hint.contains("enter Select"),
        searching: hint.contains("Clear search"),
        search_focused: false,
    })
}

/// agy's `/effort` picker (1.5.26): `Set Effort`, the slider, and the key
/// hint `Keyboard: ←/→ Effort  enter Select  esc Go Back`.
pub fn agy_effort_picker(s: &Screen) -> Option<Slider> {
    let (title, keys) = agy_picker_rows(s, "Set Effort")?;
    let (levels, at) = agy_slider(s, title + 1, keys)?;
    Some(Slider { levels, at, applies: s.text(keys).contains("enter Select") })
}

/// agy answered `/effort` with `Effort isn't adjustable for <model>.`: the
/// last transcript row above its input box, under the `> /effort` echo.
pub fn agy_effort_not_adjustable(s: &Screen) -> bool {
    let rule = |i: usize| {
        let t = s.text(i);
        t.chars().count() >= 8 && t.chars().all(|c| c == '─')
    };
    // The input box: the lowest `>` row at column 0 under a rule.
    let Some(input) = (1..s.rows.len()).rev().find(|&i| s.text(i).starts_with('>') && rule(i - 1)) else { return false };
    let Some(out) = (0..input - 1).rev().find(|&i| !s.rows[i].is_blank()) else { return false };
    let said = s.text(out).trim_start().trim_start_matches('⎿').trim_start();
    if !said.starts_with("Effort isn't adjustable for ") {
        return false;
    }
    (0..out).rev().find(|&i| s.text(i).starts_with("> ")).is_some_and(|i| s.text(i).trim() == "> /effort")
}

// ---------------------------------------------------------------------------
// Walks

/// Moves through an ordered list one step at a time with two keys, each
/// step checked on the next screen.
#[derive(Debug, Default)]
struct Steps {
    from: Option<String>,
    want: Option<String>,
    presses: usize,
}

enum Step {
    /// The target is selected.
    Done,
    Key(&'static str),
    /// The last key's effect is not shown yet.
    Wait,
    /// The selection is somewhere the last key did not lead.
    Lost,
}

impl Steps {
    fn step(&mut self, now: &str, order: &[String], target: &str, keys: (&'static str, &'static str)) -> Step {
        if let Some(w) = &self.want {
            if now == w {
                self.want = None;
                self.from = None;
            } else if self.from.as_deref() == Some(now) {
                return Step::Wait;
            } else {
                return Step::Lost;
            }
        }
        if now == target {
            return Step::Done;
        }
        let pos = |v: &str| order.iter().position(|o| o == v);
        let (Some(ci), Some(ti)) = (pos(now), pos(target)) else { return Step::Lost };
        if self.presses > order.len() * 2 + 2 {
            return Step::Lost;
        }
        let ni = if ti > ci { ci + 1 } else { ci - 1 };
        self.from = Some(now.to_owned());
        self.want = Some(order[ni].clone());
        self.presses += 1;
        Step::Key(if ti > ci { keys.1 } else { keys.0 })
    }
}

/// Leaving a picker after a mismatch: Esc while the picker is shown, one
/// press at a time, each after the screen showed the last one's effect;
/// then the reason.
#[derive(Debug, Clone)]
struct Leaving {
    reason: SettingNotApplied,
    why: &'static str,
    /// What the picker showed when Esc was last pressed (None: not yet).
    pressed_on: Option<String>,
    presses: usize,
}

impl Leaving {
    fn new(reason: SettingNotApplied, why: &'static str) -> Self {
        Leaving { reason, why, pressed_on: None, presses: 0 }
    }

    /// `shown`: the picker's state now (None: it is gone).
    fn next(&mut self, shown: Option<String>) -> SettingMove {
        match shown {
            None => SettingMove::Stop(self.reason.clone(), self.why),
            Some(now) if self.pressed_on.as_ref() != Some(&now) && self.presses < 3 => {
                self.pressed_on = Some(now);
                self.presses += 1;
                SettingMove::Keys(vec!["esc"])
            }
            Some(_) => SettingMove::Again,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Opening,
    Search,
    Model,
    Effort,
    Closing,
}

/// Claude Code's `/model` (2.1.332): the target is the catalog's row at its
/// index; the cursor goes there with ↑/↓, one row at a time, and the row
/// must show the target's display name and description (display names
/// repeat where several aliases route to one model). The effort the
/// current model had (its effort row when the picker opens) is kept with
/// ←/→ where the new model takes it; else the picker's own. Then `s`: this
/// session only (Enter and a digit save the default and are never
/// pressed). A scrolling catalog's picker opens with its search field
/// focused and no `s` in the footer: ↓ once gives the list the focus, and
/// the walk goes on only once the footer offers `s`. Once the conversation
/// has a turn, `s` opens a cached-context confirmation (2.1.337, "Switch
/// model?"): Enter on its Yes row, which applies the model for this session
/// only, when that row names the target ([`confirming`]).
pub fn claude_model_walk(t: &Target) -> Box<dyn SettingWalk> {
    Box::new(ClaudeModel {
        t: t.clone(),
        phase: Phase::Opening,
        focusing: false,
        keep: None,
        from: None,
        want: None,
        presses: 0,
        effort: Steps::default(),
        leaving: None,
        entered: false,
    })
}

struct ClaudeModel {
    t: Target,
    phase: Phase,
    /// ↓ was pressed to move the focus from the search field to the list.
    focusing: bool,
    keep: Option<String>,
    /// The cursor row's number before the last arrow, and where it should
    /// land.
    from: Option<usize>,
    want: Option<usize>,
    presses: usize,
    effort: Steps,
    leaving: Option<Leaving>,
    /// Enter was pressed on the confirmation after `s`.
    entered: bool,
}

/// What a Claude Code walk sees of its picker: the confirmation after `s`,
/// the model picker or the effort slider (None: none is shown).
fn claude_shown(s: &Screen) -> Option<String> {
    claude_switch_confirm(s)
        .map(|c| format!("confirm {}", c.on_yes))
        .or_else(|| claude_model_picker(s).map(|p| format!("{:?}", p.cursor)))
        .or_else(|| claude_effort_picker(s).map(|p| format!("{:?}", p.at)))
}

/// After `s`, Claude Code's cached-context confirmation: Enter on its Yes
/// row (this session only, as `s`) when that row names the walk's target
/// and the cursor is on it; otherwise the walk leaves (Esc on the
/// confirmation goes back to the picker, the next Esc closes the picker).
enum Confirming {
    Press,
    /// Enter was pressed; the confirmation has not closed yet.
    Wait,
    Leave(SettingNotApplied, &'static str),
}

fn confirming(c: &SwitchConfirm, names_target: bool, entered: &mut bool) -> Confirming {
    if !names_target {
        return Confirming::Leave(SettingNotApplied::ValueNotOffered, "the agent asks to switch to another value than the walk's");
    }
    if !c.on_yes {
        return Confirming::Leave(SettingNotApplied::PickerUnreadable, "the confirmation's selection is not on Yes");
    }
    if *entered {
        return Confirming::Wait;
    }
    *entered = true;
    Confirming::Press
}

/// Whether the confirmation's Yes row names the target model: its value,
/// its display name, or the model the default row says it is now
/// (`Use the default model (currently <model>)`).
fn names_model(t: &Target, to: &str) -> bool {
    let norm = |v: &str| squash(v).to_lowercase();
    let mut names = vec![t.value.clone()];
    names.extend(t.label.clone());
    if let Some((_, rest)) = t.description.as_deref().and_then(|d| d.split_once("(currently ")) {
        names.push(rest.trim_end().trim_end_matches(')').to_owned());
    }
    names.iter().any(|n| norm(n) == norm(to))
}

impl ClaudeModel {
    fn leave(&mut self, s: &Screen, reason: SettingNotApplied, why: &'static str) -> SettingMove {
        self.leaving = Some(Leaving::new(reason, why));
        self.leaving.as_mut().unwrap().next(claude_shown(s))
    }
}

impl SettingWalk for ClaudeModel {
    fn next(&mut self, s: &Screen) -> SettingMove {
        use SettingNotApplied::{PickerUnreadable, ValueNotOffered};
        if let Some(l) = self.leaving.as_mut() {
            return l.next(claude_shown(s));
        }
        if self.phase == Phase::Closing {
            if let Some(c) = claude_switch_confirm(s) {
                return match confirming(&c, names_model(&self.t, &c.to), &mut self.entered) {
                    Confirming::Press => SettingMove::Keys(vec!["enter"]),
                    Confirming::Wait => SettingMove::Again,
                    Confirming::Leave(r, why) => self.leave(s, r, why),
                };
            }
            return if claude_shown(s).is_none() { SettingMove::Applied } else { SettingMove::Again };
        }
        let Some(p) = claude_model_picker(s) else { return SettingMove::Again };
        if self.phase == Phase::Opening {
            if !p.applies {
                if p.search_focused {
                    // The search field has the focus (`s` would be typed
                    // into it): ↓ once, then the footer must offer `s`.
                    if self.focusing {
                        return SettingMove::Again;
                    }
                    self.focusing = true;
                    return SettingMove::Keys(vec!["down"]);
                }
                return self.leave(s, PickerUnreadable, "the picker offers no key for this session only");
            }
            self.keep = p.cursor.filter(|&c| p.rows[c].current).and(p.effort.clone());
            self.phase = Phase::Model;
        }
        let Some(c) = p.cursor else { return self.leave(s, PickerUnreadable, "the picker shows no selection") };
        let Some(cn) = p.rows[c].number else { return self.leave(s, PickerUnreadable, "the picker's rows are not numbered") };
        let Some(target) = self.t.index.map(|i| i + 1) else { return self.leave(s, ValueNotOffered, "the model is not in the agent's catalog") };
        if self.phase == Phase::Model {
            if let Some(w) = self.want {
                if cn == w {
                    self.want = None;
                    self.from = None;
                } else if Some(cn) == self.from {
                    return SettingMove::Again;
                } else if self.from.is_some_and(|f| w > f && cn < f) {
                    // Down wrapped to the top: the picker has fewer rows.
                    return self.leave(s, ValueNotOffered, "the picker has fewer models than the agent's catalog");
                } else {
                    return self.leave(s, PickerUnreadable, "the selection did not move one row");
                }
            }
            let same = |r: &PickerRow| r.label == self.t.label.clone().unwrap_or_else(|| self.t.value.clone()) && same_description(r.description.as_deref(), self.t.description.as_deref());
            // The target's row, once it is on the screen, must be the target.
            if let Some(r) = p.rows.iter().find(|r| r.number == Some(target)) {
                if !same(r) {
                    return self.leave(s, ValueNotOffered, "the picker's model at the catalog's place is another one");
                }
            }
            if cn != target {
                if self.presses > 64 {
                    return self.leave(s, PickerUnreadable, "the selection did not reach the model");
                }
                let down = cn < target;
                self.from = Some(cn);
                self.want = Some(if down { cn + 1 } else { cn - 1 });
                self.presses += 1;
                return SettingMove::Keys(vec![if down { "down" } else { "up" }]);
            }
            self.phase = Phase::Effort;
        }
        // The effort: the current model's, where the new one takes it.
        let order: Vec<String> = self.t.efforts.clone().unwrap_or_default();
        let keep = self.keep.clone().filter(|k| order.contains(k));
        if let (Some(k), Some(now)) = (keep, p.effort.clone()) {
            match self.effort.step(&now, &order, &k, ("left", "right")) {
                Step::Done => {}
                Step::Key(key) => return SettingMove::Keys(vec![key]),
                Step::Wait => return SettingMove::Again,
                Step::Lost => return self.leave(s, PickerUnreadable, "the effort did not move one level"),
            }
        }
        self.phase = Phase::Closing;
        SettingMove::Keys(vec!["s"])
    }

    fn stalled(&mut self, s: &Screen) -> SettingMove {
        if let Some(l) = &self.leaving {
            return SettingMove::Stop(l.reason.clone(), l.why);
        }
        if claude_shown(s).is_some() {
            return self.leave(s, SettingNotApplied::PickerUnreadable, "the picker did not show what the keys should have done");
        }
        SettingMove::Stop(SettingNotApplied::PickerUnreadable, "the picker did not open")
    }
}

/// Claude Code's `/effort` (2.1.332): the slider moved with ←/→ one level
/// at a time until it shows the target, then `s` (this session only), and
/// Enter on the Yes row of the confirmation `s` may open ("Change effort
/// level?", 2.1.337) when it names the target level.
pub fn claude_effort_walk(t: &Target) -> Box<dyn SettingWalk> {
    Box::new(SliderWalk { t: t.clone(), phase: Phase::Opening, steps: Steps::default(), leaving: None, agy: false, entered: false })
}

/// agy's `/effort` (1.5.26): the same slider walk, applied with Enter; a
/// model whose effort agy cannot adjust answers with a line instead of the
/// slider.
pub fn agy_effort_walk(t: &Target) -> Box<dyn SettingWalk> {
    Box::new(SliderWalk { t: t.clone(), phase: Phase::Opening, steps: Steps::default(), leaving: None, agy: true, entered: false })
}

struct SliderWalk {
    t: Target,
    phase: Phase,
    steps: Steps,
    leaving: Option<Leaving>,
    agy: bool,
    /// Claude Code: Enter was pressed on the confirmation after `s`.
    entered: bool,
}

impl SliderWalk {
    fn slider(&self, s: &Screen) -> Option<Slider> {
        if self.agy {
            agy_effort_picker(s)
        } else {
            claude_effort_picker(s)
        }
    }

    fn shown(&self, s: &Screen) -> Option<String> {
        if self.agy {
            agy_effort_picker(s).map(|p| format!("{:?}", p.at))
        } else {
            claude_shown(s)
        }
    }

    fn leave(&mut self, s: &Screen, reason: SettingNotApplied, why: &'static str) -> SettingMove {
        self.leaving = Some(Leaving::new(reason, why));
        let shown = self.shown(s);
        self.leaving.as_mut().unwrap().next(shown)
    }
}

impl SettingWalk for SliderWalk {
    fn next(&mut self, s: &Screen) -> SettingMove {
        use SettingNotApplied::{PickerUnreadable, ValueNotOffered};
        if self.leaving.is_some() {
            let shown = self.shown(s);
            return self.leaving.as_mut().unwrap().next(shown);
        }
        if self.phase == Phase::Closing {
            if let Some(c) = claude_switch_confirm(s).filter(|_| !self.agy) {
                return match confirming(&c, effort_word(&c.to) == self.t.value, &mut self.entered) {
                    Confirming::Press => SettingMove::Keys(vec!["enter"]),
                    Confirming::Wait => SettingMove::Again,
                    Confirming::Leave(r, why) => self.leave(s, r, why),
                };
            }
            return if self.shown(s).is_none() { SettingMove::Applied } else { SettingMove::Again };
        }
        let Some(p) = self.slider(s) else {
            if self.agy && self.phase == Phase::Opening && agy_effort_not_adjustable(s) {
                return SettingMove::Stop(ValueNotOffered, "agy says the model's effort is not adjustable");
            }
            return SettingMove::Again;
        };
        if self.phase == Phase::Opening {
            if !p.applies {
                return self.leave(s, PickerUnreadable, "the slider offers no key that applies the level");
            }
            if !p.levels.contains(&self.t.value) {
                return self.leave(s, ValueNotOffered, "the slider does not offer this effort");
            }
            self.phase = Phase::Effort;
        }
        let Some(at) = p.at else { return self.leave(s, PickerUnreadable, "the slider shows no selected level") };
        let now = p.levels[at].clone();
        match self.steps.step(&now, &p.levels, &self.t.value, ("left", "right")) {
            Step::Done => {
                self.phase = Phase::Closing;
                SettingMove::Keys(vec![if self.agy { "enter" } else { "s" }])
            }
            Step::Key(k) => SettingMove::Keys(vec![k]),
            Step::Wait => SettingMove::Again,
            Step::Lost => self.leave(s, PickerUnreadable, "the effort did not move one level"),
        }
    }

    fn stalled(&mut self, s: &Screen) -> SettingMove {
        if let Some(l) = &self.leaving {
            return SettingMove::Stop(l.reason.clone(), l.why);
        }
        if self.shown(s).is_some() {
            return self.leave(s, SettingNotApplied::PickerUnreadable, "the slider did not show what the keys should have done");
        }
        SettingMove::Stop(SettingNotApplied::PickerUnreadable, "the picker did not open")
    }
}

/// agy's `/model` (1.5.26): the target's id (a built-in model: its name)
/// typed into the search box as literal characters (agy ignores a paste
/// there), the cursor moved with ↑/↓ within the filtered list to the row
/// that shows exactly the target (its id or label), one row at a time, then
/// Enter (which agy also saves as its default: the choices' `scope` says
/// so). The list's order and range change between opens, so rows are
/// matched by what they show, never by place. The search box shows only
/// the tail of a long id (`una:medium`), so it is checked only for having
/// taken the text (it shows an end of it), and the row decides.
pub fn agy_model_walk(t: &Target) -> Box<dyn SettingWalk> {
    Box::new(AgyModel { t: t.clone(), phase: Phase::Opening, from: None, want: None, presses: 0, leaving: None })
}

struct AgyModel {
    t: Target,
    phase: Phase,
    from: Option<String>,
    want: Option<String>,
    presses: usize,
    leaving: Option<Leaving>,
}

/// Whether a search box that shows `shown` holds `typed`: all of it, or its
/// end where the box is narrower than the text (with or without `…`).
fn shows_end_of(shown: &str, typed: &str) -> bool {
    let shown = shown.trim().trim_start_matches('…').trim_start();
    !shown.is_empty() && typed.ends_with(shown)
}

fn agy_shown(s: &Screen) -> Option<String> {
    agy_model_picker(s).map(|p| format!("{:?} {}", p.search, p.searching))
}

impl AgyModel {
    fn leave(&mut self, s: &Screen, reason: SettingNotApplied, why: &'static str) -> SettingMove {
        self.leaving = Some(Leaving::new(reason, why));
        self.leaving.as_mut().unwrap().next(agy_shown(s))
    }
}

impl SettingWalk for AgyModel {
    fn next(&mut self, s: &Screen) -> SettingMove {
        use SettingNotApplied::{PickerUnreadable, ValueNotOffered};
        if let Some(l) = self.leaving.as_mut() {
            return l.next(agy_shown(s));
        }
        let p = agy_model_picker(s);
        if self.phase == Phase::Closing {
            return if p.is_none() { SettingMove::Applied } else { SettingMove::Again };
        }
        let Some(p) = p else { return SettingMove::Again };
        match self.phase {
            Phase::Opening => {
                if !p.applies {
                    return self.leave(s, PickerUnreadable, "the picker offers no key that selects");
                }
                if p.search.as_deref().is_some_and(|q| !q.is_empty()) {
                    return self.leave(s, PickerUnreadable, "the picker opened with a search already typed");
                }
                self.phase = Phase::Search;
                return SettingMove::Type(self.t.value.clone());
            }
            Phase::Search => {
                if !shows_end_of(p.search.as_deref().unwrap_or(""), &self.t.value) {
                    return SettingMove::Again;
                }
                self.phase = Phase::Model;
            }
            _ => {}
        }
        let is_target = |r: &PickerRow| r.label == self.t.value || self.t.label.as_deref() == Some(r.label.as_str());
        let Some(ti) = p.rows.iter().position(is_target) else {
            return self.leave(s, ValueNotOffered, "agy's picker does not list the model");
        };
        let Some(c) = p.cursor else { return self.leave(s, PickerUnreadable, "the picker shows no selection") };
        let now = p.rows[c].label.clone();
        if let Some(w) = &self.want {
            if now == *w {
                self.want = None;
                self.from = None;
            } else if self.from.as_ref() == Some(&now) {
                return SettingMove::Again;
            } else {
                return self.leave(s, PickerUnreadable, "the selection did not move one row");
            }
        }
        if ti == c {
            self.phase = Phase::Closing;
            return SettingMove::Keys(vec!["enter"]);
        }
        if self.presses > 64 {
            return self.leave(s, PickerUnreadable, "the selection did not reach the model");
        }
        let down = ti > c;
        self.from = Some(now);
        self.want = Some(p.rows[if down { c + 1 } else { c - 1 }].label.clone());
        self.presses += 1;
        SettingMove::Keys(vec![if down { "down" } else { "up" }])
    }

    fn stalled(&mut self, s: &Screen) -> SettingMove {
        if let Some(l) = &self.leaving {
            return SettingMove::Stop(l.reason.clone(), l.why);
        }
        if agy_shown(s).is_some() {
            return self.leave(s, SettingNotApplied::PickerUnreadable, "the picker did not show what the keys should have done");
        }
        SettingMove::Stop(SettingNotApplied::PickerUnreadable, "the picker did not open")
    }
}
