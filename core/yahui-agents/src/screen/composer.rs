//! One finder for the input box (the composer) of every agent whose box
//! starts with a prompt mark at column 0 (Codex `›`, Claude Code `❯`, agy
//! `>`).
//!
//! A TUI redraws its decorations from version to version: rules above or
//! below the box, blank rows, notices, status rows, how many footer rows.
//! What stays is the prompt mark at column 0, whether the text after it is
//! the agent's faint placeholder or typed text, and that what is under it
//! is not the transcript. So the finder relies only on these:
//!
//! 1. the prompt row is the lowest row that starts with one of the agent's
//!    marks at column 0 and is not the transcript's echo of a message (in a
//!    styled read the agent draws its echo differently: [`Spec::echo`]).
//!    Only that row is tried; a higher one is the transcript;
//! 2. a rule right above it makes the box a ruled one: its interior runs
//!    down to the next rule (blank rows, indented continuations and the
//!    draft's own blank lines included), which must be a lower rule as wide
//!    as the upper one;
//! 3. without a rule above, an agent that draws its box without rules
//!    ([`Spec::unruled`]) has the prompt row and its indented continuation
//!    rows, a gap, and a row that is not the transcript's.
//!
//! What is under the box (status rows, key hints, panels, notices) is not
//! part of it: [`Composer::below`] is where it starts, for the reader that
//! wants it. The finder says nothing about menus or dialogs over the box;
//! each reader checks those first.

use super::*;

/// What an agent's box looks like: its parameters for [`find`].
#[derive(Clone, Copy)]
pub struct Spec {
    /// The prompt marks the box's first row starts with, at column 0,
    /// followed by a space (or a no-break space) or nothing.
    pub marks: &'static [char],
    /// A row that can be the box's upper rule: its width in cells.
    pub upper_rule: fn(&str) -> Option<usize>,
    /// A row that can be the box's lower rule: its width in cells (the same
    /// as the upper one's for a box).
    pub lower_rule: fn(&str) -> Option<usize>,
    /// The most rows between the rules (or a box without rules holds).
    pub max_rows: usize,
    /// A prompt row the transcript drew (the echo of a sent message), told
    /// by its style; never the box. `false` for every row of a text read.
    pub echo: fn(&Row) -> bool,
    /// The box can be drawn without rules: then the first row after its gap
    /// passes this (it is not the transcript's next cell). `None`: a box
    /// always has rules.
    pub unruled: Option<fn(&str) -> bool>,
    /// How the agent draws an empty box ([`content`]).
    pub placeholder: Placeholder,
}

/// How an agent shows that its box is empty.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placeholder {
    /// Nothing: any text in the box is typed.
    None,
    /// A faint placeholder; a text-only read cannot tell it from typed text
    /// (`Unreadable`).
    Faint,
    /// A faint placeholder with the cursor drawn in reverse video on one of
    /// its cells; a text-only read has no faint cells (a draft).
    FaintWithCursor,
}

/// The box as found: row indices into the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Composer {
    /// The upper rule (a ruled box).
    pub upper: Option<usize>,
    /// The prompt row.
    pub top: usize,
    /// The last row of the interior (the prompt row for a one-row box).
    pub end: usize,
    /// The lower rule (a ruled box).
    pub lower: Option<usize>,
    /// The first non-blank row under the box (under its lower rule, or after
    /// its gap), if any.
    pub below: Option<usize>,
}

impl Composer {
    /// The box's first row: its upper rule, or its prompt row.
    pub fn first(&self) -> usize {
        self.upper.unwrap_or(self.top)
    }

    /// The box's last row: its lower rule, or its last interior row.
    pub fn last(&self) -> usize {
        self.lower.unwrap_or(self.end)
    }
}

/// The narrowest rule a box is read with, in cells. Agents draw their box's
/// rules as wide as the pane, so a rule's width says nothing about which rule
/// is the box's (the pairing does); this only keeps a few dashes in text from
/// counting as one.
pub const MIN_RULE: usize = 8;

/// A row made only of `─`, at least [`MIN_RULE`] wide: its width.
pub fn plain_rule(t: &str) -> Option<usize> {
    let n = t.chars().count();
    (n >= MIN_RULE && t.chars().all(|c| c == '─')).then_some(n)
}

/// Whether `t` starts with one of `marks` at column 0, followed by a space,
/// a no-break space or nothing.
pub fn marked(t: &str, marks: &[char]) -> bool {
    let mut it = t.chars();
    it.next().is_some_and(|c| marks.contains(&c)) && it.next().is_none_or(|c| c == ' ' || c == '\u{a0}')
}

/// The prompt row: the lowest row with a mark at column 0 that is not an
/// echo.
pub fn prompt_row(s: &Screen, spec: &Spec) -> Option<usize> {
    let last = s.last_nonblank()?;
    (0..=last).rev().find(|&i| marked(s.text(i), spec.marks) && !(spec.echo)(&s.rows[i]))
}

/// The input box, found as the module says; `None` when the prompt row is
/// not one.
pub fn find(s: &Screen, spec: &Spec) -> Option<Composer> {
    let last = s.last_nonblank()?;
    let top = prompt_row(s, spec)?;
    let next_nonblank = |from: usize| (from..=last).find(|&i| !s.rows[i].is_blank());
    if let Some(w) = top.checked_sub(1).and_then(|u| (spec.upper_rule)(s.text(u))) {
        let rule = |i: usize| (spec.upper_rule)(s.text(i)).is_some() || (spec.lower_rule)(s.text(i)).is_some();
        let lower = (top + 1..=last.min(top.saturating_add(spec.max_rows))).find(|&i| rule(i))?;
        if (spec.lower_rule)(s.text(lower)) != Some(w) {
            return None;
        }
        return Some(Composer { upper: Some(top - 1), top, end: lower - 1, lower: Some(lower), below: next_nonblank(lower + 1) });
    }
    let not_transcript = spec.unruled?;
    let mut end = top;
    while end < last && !s.rows[end + 1].is_blank() {
        if !s.text(end + 1).starts_with("  ") || end - top >= spec.max_rows {
            return None;
        }
        end += 1;
    }
    let below = next_nonblank(end + 1)?;
    not_transcript(s.text(below)).then_some(Composer { upper: None, top, end, lower: None, below: Some(below) })
}

/// Empty, a draft or unreadable, from the box's interior: the text after
/// the mark on the prompt row and every interior row under it. No text is
/// `Empty` (an agent with a placeholder that can show a bare mark checks
/// that case itself first).
pub fn content(s: &Screen, c: &Composer, placeholder: Placeholder) -> InputBox {
    let cells = || {
        (c.top..=c.end).flat_map(move |r| {
            let row = &s.rows[r];
            row.text.chars().enumerate().skip(usize::from(r == c.top)).filter(|(_, ch)| !ch.is_whitespace()).map(move |(i, _)| (row, i))
        })
    };
    if cells().next().is_none() {
        return InputBox::Empty;
    }
    match placeholder {
        Placeholder::None => InputBox::Draft,
        Placeholder::Faint if !s.styled => InputBox::Unreadable,
        Placeholder::Faint => {
            if cells().all(|(row, i)| row.faint_at(i)) {
                InputBox::Empty
            } else {
                InputBox::Draft
            }
        }
        Placeholder::FaintWithCursor => {
            let (mut faint, mut cursor) = (false, 0);
            for (row, i) in cells() {
                if row.faint_at(i) {
                    faint = true;
                } else if row.reverse_at(i) {
                    cursor += 1;
                } else {
                    return InputBox::Draft;
                }
            }
            if faint && cursor <= 1 {
                InputBox::Empty
            } else {
                InputBox::Draft
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dash(t: &str) -> Option<usize> {
        (t.chars().count() >= 8 && t.chars().all(|c| c == '─')).then(|| t.chars().count())
    }

    const SPEC: Spec = Spec {
        marks: &['›'],
        upper_rule: dash,
        lower_rule: dash,
        max_rows: 40,
        echo: |r| r.faint_at(0),
        unruled: Some(|t| t.starts_with("  ")),
        placeholder: Placeholder::Faint,
    };

    #[test]
    fn ruled_box_with_a_blank_line_inside() {
        let s = Screen::from_text("› echo\n\n──────────\n› one\n\n  two\n──────────\n  status\n  hints");
        assert_eq!(find(&s, &SPEC), Some(Composer { upper: Some(2), top: 3, end: 5, lower: Some(6), below: Some(7) }));
    }

    #[test]
    fn box_without_rules() {
        let s = Screen::from_text("› echo\n\n• reply\n\n› draft\n  more\n\n  status");
        assert_eq!(find(&s, &SPEC), Some(Composer { upper: None, top: 4, end: 5, lower: None, below: Some(7) }));
        // The transcript's next cell after the gap: no box.
        assert_eq!(find(&Screen::from_text("› hello\n\n• reply"), &SPEC), None);
    }

    #[test]
    fn only_the_lowest_mark_is_tried() {
        // The lowest mark has no lower rule: the box above is not taken.
        let s = Screen::from_text("──────────\n› box\n──────────\n\n› stray");
        assert_eq!(find(&s, &SPEC), None);
        // Rules of another width are no box.
        assert_eq!(find(&Screen::from_text("──────────\n› box\n────────────\n  s"), &SPEC), None);
    }

    #[test]
    fn a_styled_echo_is_skipped() {
        let s = Screen::from_ansi("──────────\n› box\n──────────\n\x1b[2m›\x1b[22m echo below");
        assert_eq!(find(&s, &SPEC).map(|c| c.top), Some(1));
    }

    #[test]
    fn marks_need_a_space_after() {
        assert!(marked("›", &['›']) && marked("› x", &['›']) && marked("❯\u{a0}x", &['❯']));
        assert!(!marked("›x", &['›']) && !marked(" › x", &['›']));
    }
}
