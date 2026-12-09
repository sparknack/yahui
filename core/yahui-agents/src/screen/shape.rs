//! A screen's shape: its bottom rows described as structure, without any of
//! their text (`ScreenDiagnosis.screen_shape`, 03.03 §9 "Send anyway").
//!
//! When a reader does not recognise a screen, the refusal says what the
//! screen looked like, so a new agent version's change can be seen without
//! the user's text leaving the machine. Each row becomes one item, top to
//! bottom, separated by ` / `:
//!
//! - `blank` (a run of blank rows is one item);
//! - `rule(─,full)`: a horizontal rule, its glyph, `full` (as wide as the
//!   screen's widest row, nearly) or `partial`, its corner glyphs, and
//!   `text` when something else is drawn in it (a named rule);
//! - `prompt(›,faint text)`: a row that starts with a prompt mark, the
//!   mark, its style, and what follows it: `empty`, `faint text` or
//!   `text`;
//! - `box(│)`: a row inside a box's side borders, followed by what is
//!   inside (`box(│) prompt(>,empty)`);
//! - `status`, `hints`, `text`: other rows; `status` when some of it is
//!   coloured, `hints` when it is split by separator glyphs (`·`, `│`, `•`),
//!   else `text`; with the row's leading glyph and separator, and its
//!   style (`faint`, `inverse`, `coloured`).
//!
//! Only glyphs that are neither letters nor digits (nor white space nor
//! the description's own punctuation) are ever copied; at most
//! [`SHAPE_MAX`] characters (the top rows are left out first).

use super::{Row, Screen, DEFAULT};

/// The longest shape, in characters.
pub const SHAPE_MAX: usize = 400;

/// How many rows from the bottom (the last row that is not blank) are
/// described.
pub const SHAPE_ROWS: usize = 12;

/// The words a shape uses (every letter in it belongs to one of them).
pub const VOCABULARY: &[&str] = &[
    "blank", "rule", "full", "partial", "prompt", "empty", "text", "faint", "box", "status", "hints", "inverse", "coloured",
];

/// Marks a prompt row starts with.
const PROMPT_MARKS: &[char] = &['›', '>', '❯', '❱', '»', '▌', '┃', '→', '$', '%', '#', 'λ', '▶', '➜'];
/// Glyphs a horizontal rule is drawn with.
const RULE: &[char] = &['─', '━', '═', '╌', '╍', '┄', '┅', '┈', '┉', '-', '—', '_', '▔', '▁', '⎯', '╴', '╶', '╸', '╺'];
/// A box's corners and joints on a rule row.
const CORNERS: &[char] = &['╭', '╮', '╰', '╯', '┌', '┐', '└', '┘', '┏', '┓', '┗', '┛', '╔', '╗', '╚', '╝', '├', '┤', '┬', '┴', '┼'];
/// A box's side borders.
const SIDES: &[char] = &['│', '┃', '║', '▏', '▕', '|'];
/// Separators between parts of a hints or status row.
const SEPARATORS: &[char] = &['·', '•', '│', '|', '∙', '⋅'];

/// The shape of `s`'s bottom rows ([`SHAPE_ROWS`] at most, from the last
/// row that is not blank).
pub fn describe(s: &Screen) -> String {
    let Some(last) = s.last_nonblank() else { return "blank".to_owned() };
    let width = s.rows.iter().map(|r| r.text.chars().count()).max().unwrap_or(0);
    let first = (last + 1).saturating_sub(SHAPE_ROWS);
    let mut items: Vec<String> = Vec::new();
    for r in &s.rows[first..=last] {
        let item = row(r, width);
        if item == "blank" && items.last().is_some_and(|l| l == "blank") {
            continue;
        }
        items.push(item);
    }
    while items.len() > 1 && joined(&items).chars().count() > SHAPE_MAX {
        items.remove(0);
    }
    let mut out = joined(&items);
    if out.chars().count() > SHAPE_MAX {
        out = out.chars().take(SHAPE_MAX).collect();
    }
    out
}

fn joined(items: &[String]) -> String {
    items.join(" / ")
}

/// A glyph that may be copied into a shape.
fn glyph(c: char) -> bool {
    !c.is_alphanumeric() && !c.is_whitespace() && !c.is_control() && !matches!(c, '(' | ')' | ',' | '/' | '\\' | '"' | '\'' | '`')
}

/// One row's item.
fn row(r: &Row, width: usize) -> String {
    if r.is_blank() {
        return "blank".to_owned();
    }
    let chars: Vec<char> = r.text.chars().collect();
    if let Some(rule) = rule(r, &chars, width) {
        return rule;
    }
    // Inside a box's side borders: the border, then what is inside.
    let first = chars.iter().position(|c| !c.is_whitespace()).unwrap_or(0);
    let last = chars.iter().rposition(|c| !c.is_whitespace()).unwrap_or(0);
    if SIDES.contains(&chars[first]) && last > first && SIDES.contains(&chars[last]) {
        let inner = (first + 1..last).filter(|i| !chars[*i].is_whitespace()).count();
        let side = chars[first];
        if inner == 0 {
            return format!("box({side})");
        }
        return format!("box({side}) {}", content(r, &chars, first + 1, last));
    }
    content(r, &chars, 0, chars.len())
}

/// A horizontal rule, if the row is one.
fn rule(r: &Row, chars: &[char], width: usize) -> Option<String> {
    let ink: Vec<usize> = (0..chars.len()).filter(|i| !chars[*i].is_whitespace()).collect();
    let rules: Vec<usize> = ink.iter().copied().filter(|i| RULE.contains(&chars[*i])).collect();
    if rules.len() < 3 || rules.len() * 2 < ink.len() {
        return None;
    }
    // The glyph drawn most.
    let mut counts: Vec<(char, usize)> = Vec::new();
    for i in &rules {
        match counts.iter_mut().find(|(c, _)| *c == chars[*i]) {
            Some((_, n)) => *n += 1,
            None => counts.push((chars[*i], 1)),
        }
    }
    let g = counts.iter().max_by_key(|(_, n)| *n).map(|(c, _)| *c)?;
    let span = ink.last()? - ink.first()? + 1;
    let mut parts = vec![g.to_string(), if span * 10 >= width * 9 { "full" } else { "partial" }.to_owned()];
    let corners: String = ink.iter().map(|i| chars[*i]).filter(|c| CORNERS.contains(c)).take(4).collect();
    if !corners.is_empty() {
        parts.push(corners);
    }
    if ink.iter().any(|i| !RULE.contains(&chars[*i]) && !CORNERS.contains(&chars[*i])) {
        parts.push("text".to_owned());
    }
    parts.extend(styles(r, &ink, false));
    Some(format!("rule({})", parts.join(",")))
}

/// A row (or the inside of a box row, chars `from..to`) that is no rule.
fn content(r: &Row, chars: &[char], from: usize, to: usize) -> String {
    let ink: Vec<usize> = (from..to).filter(|i| !chars[*i].is_whitespace()).collect();
    let Some(&lead) = ink.first() else { return "blank".to_owned() };
    let all: Vec<usize> = (from..to).collect();
    // A prompt: a mark, then white space or nothing.
    if PROMPT_MARKS.contains(&chars[lead]) && chars.get(lead + 1).is_none_or(|c| c.is_whitespace()) {
        let mut parts = vec![chars[lead].to_string()];
        parts.extend(styles(r, &[lead], false));
        let rest: Vec<usize> = ink.iter().copied().filter(|i| *i > lead).collect();
        let cells: Vec<usize> = all.iter().copied().filter(|i| *i > lead).collect();
        if cells.iter().any(|i| r.reverse_at(*i)) {
            parts.push("inverse".to_owned());
        }
        parts.push(
            match () {
                _ if rest.is_empty() => "empty",
                _ if rest.iter().all(|i| r.faint_at(*i)) => "faint text",
                _ => "text",
            }
            .to_owned(),
        );
        return format!("prompt({})", parts.join(","));
    }
    let sep = ink.iter().map(|i| chars[*i]).find(|c| SEPARATORS.contains(c) && *c != chars[lead]);
    let coloured = ink.iter().any(|i| coloured_at(r, *i));
    let kind = match () {
        _ if coloured => "status",
        _ if sep.is_some() => "hints",
        _ => "text",
    };
    let mut parts = Vec::new();
    if glyph(chars[lead]) {
        parts.push(chars[lead].to_string());
    }
    if let Some(s) = sep {
        parts.push(s.to_string());
    }
    parts.extend(styles(r, &all, true));
    if parts.is_empty() {
        kind.to_owned()
    } else {
        format!("{kind}({})", parts.join(","))
    }
}

/// Coloured: a foreground set and not drawn faint.
fn coloured_at(r: &Row, i: usize) -> bool {
    r.fg(i).is_some_and(|c| c != DEFAULT) && !r.faint_at(i)
}

/// The styles of the cells `at`: `faint` when every glyph is, `inverse`
/// when any cell is, `coloured` when any glyph is (`colour`).
fn styles(r: &Row, at: &[usize], colour: bool) -> Vec<String> {
    let chars: Vec<char> = r.text.chars().collect();
    let ink: Vec<usize> = at.iter().copied().filter(|i| chars.get(*i).is_some_and(|c| !c.is_whitespace())).collect();
    let mut out = Vec::new();
    if !r.styled() {
        return out;
    }
    if !ink.is_empty() && ink.iter().all(|i| r.faint_at(*i)) {
        out.push("faint".to_owned());
    }
    if at.iter().any(|i| r.reverse_at(*i)) {
        out.push("inverse".to_owned());
    }
    if colour && ink.iter().any(|i| coloured_at(r, *i)) {
        out.push("coloured".to_owned());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn fixture(agent: &str, name: &str) -> Screen {
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/screens").join(agent).join(name);
        let raw = std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
        if name.ends_with(".ansi") {
            Screen::from_ansi(&raw)
        } else {
            Screen::from_text(&raw)
        }
    }

    /// Every letter or digit in a shape is part of one of its own words.
    fn only_vocabulary(shape: &str) -> Result<(), String> {
        for w in shape.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()) {
            if !VOCABULARY.contains(&w) {
                return Err(format!("{w:?} in {shape:?}"));
            }
        }
        Ok(())
    }

    #[test]
    fn codex_and_claude_input_boxes_as_structure() {
        let codex = describe(&fixture("codex", "idle-empty.ansi"));
        assert_eq!(codex, "blank / prompt(›,faint text) / blank / status(·,coloured) / status(←,·,coloured)");
        only_vocabulary(&codex).unwrap();

        let claude = describe(&fixture("claude", "idle-empty.ansi"));
        assert!(claude.contains("rule(─,full) / prompt(❯,empty) / rule(─,full) / status(⏵,·,coloured)"), "{claude}");
        only_vocabulary(&claude).unwrap();

        // A text-only read: no styles to give.
        let plain = describe(&fixture("claude", "idle-empty.txt"));
        assert!(plain.contains("rule(─,full) / prompt(❯,empty) / rule(─,full)"), "{plain}");
    }

    #[test]
    fn no_letter_or_digit_of_any_fixture_leaves_the_screen() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/screens");
        let mut seen = 0;
        for agent in std::fs::read_dir(&dir).unwrap() {
            let agent = agent.unwrap();
            for f in std::fs::read_dir(agent.path()).unwrap() {
                let f = f.unwrap();
                let name = f.file_name().to_string_lossy().into_owned();
                if !(name.ends_with(".ansi") || name.ends_with(".txt")) {
                    continue;
                }
                let shape = describe(&fixture(&agent.file_name().to_string_lossy(), &name));
                assert!(shape.chars().count() <= SHAPE_MAX, "{name}: {}", shape.chars().count());
                only_vocabulary(&shape).unwrap_or_else(|e| panic!("{name}: {e}"));
                seen += 1;
            }
        }
        assert!(seen > 100, "{seen} fixtures");
    }

    #[test]
    fn words_digits_and_other_scripts_never_appear_and_the_length_is_bounded() {
        let d = |n: usize| "─".repeat(n);
        let s = Screen::from_text(&format!(
            "  status: secret42 · 9000 tokens\n╭{} Ünïcode 名前 {}╮\n│ > rm -rf ~/x{}│\n╰{}╯\n⏺ done 3/4 (ok)",
            d(8),
            d(8),
            " ".repeat(15),
            d(28)
        ));
        let shape = describe(&s);
        only_vocabulary(&shape).unwrap();
        assert_eq!(shape, "hints(·) / rule(─,full,╭╮,text) / box(│) prompt(>,text) / rule(─,full,╰╯) / text(⏺)");

        let tall: String = (0..200).map(|i| format!("╭─╮ word{i} │ x · y\n")).collect();
        let shape = describe(&Screen::from_text(&tall));
        assert!(shape.chars().count() <= SHAPE_MAX, "{}", shape.chars().count());
        only_vocabulary(&shape).unwrap();
        assert_eq!(describe(&Screen::from_text("\n\n")), "blank");
    }
}
