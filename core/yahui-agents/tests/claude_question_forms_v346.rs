//! Claude Code's AskUserQuestion as 2.1.341 on draws it (observed on
//! 2.1.346), read into the same form as 2.1.332's (`screen::claude`) and
//! answered by the same walk (`screen::pages::FormWalk`).
//!
//! The screens `tests/fixtures/screens/claude/ask346-*` are written by hand
//! in the layout and styles a 2.1.346 test session showed (Herdr's styled
//! read, 120 columns unless the name gives the width; the transcript above
//! each form masked, the questions written for the test). The simulated
//! form below does what 2.1.346 did with each key and draws the same
//! layout: the screens it draws are checked equal to the written ones
//! (`the_simulated_form_draws_the_written_screens`).
//!
//! What changed from 2.1.332, as observed: the header ("Ask · Fruit" for
//! one question, one that takes several choices included; "Ask  Day ✔
//! Food   Mode   Submit" for several); the hint row (lower case, `esc to
//! cancel` last, its parts following the row under the cursor, the first
//! ones left out in a narrow pane, wrapped over up to three rows at 28
//! columns); the write-in row ("Type something else", the last option,
//! Enter on it empty does nothing); no "Chat about this"; the review
//! ("<tab>: <answer>" rows, "Not answered", a hint row of its own). The
//! keys are the same: ↑/↓, Space, Enter, Tab / Shift+Tab (←/→ too), a
//! bracketed paste into the write-in row.

use std::path::Path;
use yahui_agents::screen::pages::{self, FormWalk};
use yahui_agents::screen::{claude, Dialog, DialogKind, Move, Screen, ScreenState, Walk};
use yahui_protocol::agent::{AnswerItem, NotSentReason, OptionId, Question, QuestionId, QuestionOption};

fn path(name: &str, ext: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/screens/claude").join(format!("{name}.{ext}"))
}

/// A written screen as Herdr reads it (styles kept).
fn real(name: &str) -> Screen {
    let p = path(name, "ansi");
    Screen::from_ansi(&std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display())))
}

fn real_text(name: &str) -> Screen {
    let p = path(name, "txt");
    Screen::from_text(&std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display())))
}

fn dialog(s: ScreenState) -> Dialog {
    match s {
        ScreenState::Dialog { dialog } => dialog,
        other => panic!("not a dialog: {other:?}"),
    }
}

fn read(name: &str) -> Dialog {
    dialog(claude::read(&real(name)))
}

/// The screens the simulated form draws (120 columns).
const DRAWN: &[&str] = &[
    "ask346-fruit",
    "ask346-fruit-on-write-in",
    "ask346-fruit-typed",
    "ask346-tools",
    "ask346-tools-on-submit",
    "ask346-day",
    "ask346-food",
    "ask346-food-two-lines",
    "ask346-food-on-next",
    "ask346-mode-typed",
    "ask346-day-again",
    "ask346-review",
    "ask346-review-partial",
];

/// Narrow panes.
const NARROW: &[&str] = &["ask346-mode-w60", "ask346-mode-w40", "ask346-mode-w28", "ask346-tea-on-write-in-w50", "ask346-tea-on-write-in-w28", "ask346-plan-w34"];

// ---------------------------------------------------------------------------
// The questions, and the record's questions as the Claude Code reader takes
// them from the tool call (ids `q<i>`, options `q<i>o<j>`, free text always
// accepted).

#[derive(Debug)]
struct Q {
    header: &'static str,
    text: &'static str,
    multi: bool,
    options: &'static [(&'static str, &'static str)],
}

const FRUIT: Q = Q { header: "Fruit", text: "Which fruit?", multi: false, options: &[("Apple", "Crisp"), ("Pear", "Soft")] };
const TOOLS: Q = Q { header: "Tools", text: "Which tools do you use?", multi: true, options: &[("Hammer", "Heavy"), ("Saw", "Sharp"), ("Glue", "Sticky")] };
const DAY: Q = Q { header: "Day", text: "Which day?", multi: false, options: &[("Monday", "Start"), ("Friday", "End")] };
const FOOD: Q = Q { header: "Food", text: "Which foods?", multi: true, options: &[("Rice", "Grain"), ("Beans", "Legume"), ("Corn", "Maize")] };
const MODE: Q = Q { header: "Mode", text: "Which mode?", multi: false, options: &[("Fast", "Quick"), ("Safe", "Careful")] };
const TEA: Q = Q { header: "Tea", text: "Which tea?", multi: false, options: &[("Green", "Light"), ("Black", "Strong")] };
const PLAN: Q = Q {
    header: "Plan",
    text: "Which of the two plans should the team follow for the next small release?",
    multi: false,
    options: &[("Plan one", "Ship the smaller change first, the rest later"), ("Plan two", "All at once")],
};

fn record(qs: &[&Q]) -> Vec<Question> {
    qs.iter()
        .enumerate()
        .map(|(i, q)| Question {
            id: QuestionId::from(format!("q{i}")),
            text: q.text.to_owned(),
            header: Some(q.header.to_owned()),
            options: q
                .options
                .iter()
                .enumerate()
                .map(|(j, (l, d))| QuestionOption { id: OptionId::from(format!("q{i}o{j}")), label: (*l).to_owned(), description: Some((*d).to_owned()), preview: None })
                .collect(),
            multi_select: Some(q.multi),
            allows_text: Some(true),
            secret: None,
            value_type: None,
            required: None,
        })
        .collect()
}

/// Question `i`'s answer: its options `opts` and typed `text`.
fn ans(i: usize, opts: &[usize], text: Option<&str>) -> AnswerItem {
    AnswerItem {
        question_id: QuestionId::from(format!("q{i}")),
        option_ids: opts.iter().map(|j| OptionId::from(format!("q{i}o{j}"))).collect(),
        text: text.map(str::to_owned),
    }
}

/// One option per question.
fn picks(choices: &[usize]) -> Vec<AnswerItem> {
    choices.iter().enumerate().map(|(i, c)| ans(i, &[*c], None)).collect()
}

// ---------------------------------------------------------------------------
// The form as Claude Code 2.1.346 draws it and takes keys, simulated.

#[derive(Debug, Clone, PartialEq)]
enum End {
    /// The answers sent: each answered question, its answer as the record
    /// keys it, and the note that goes with a single choice (the text left
    /// in the write-in row; `toolUseResult.annotations`).
    Sent(Vec<(String, String, Option<String>)>),
    /// "Cancel" on the review.
    Cancelled,
}

#[derive(Debug, Clone)]
struct Form {
    qs: Vec<&'static Q>,
    /// Several questions: tabs and a review. One question has neither,
    /// several choices or one.
    tabs: bool,
    /// The question shown; `qs.len()`: the review.
    tab: usize,
    /// The cursor in ↑/↓ order: the options, the write-in row, the "Next" /
    /// "Submit" row (several choices).
    cursor: usize,
    choice: Vec<Option<usize>>,
    ticks: Vec<Vec<bool>>,
    text: Vec<String>,
    /// A single-choice question's answer is its text.
    text_chosen: Vec<bool>,
    end: Option<End>,
    keys: Vec<String>,
}

const WIDTH: usize = 120;
const NAV: &str = "↑/↓ to navigate";
const SWITCH: &str = "←/→ to switch";
const ESC: &str = "esc to cancel";
const VIM: &str = "ctrl+g to edit in Vim";

impl Form {
    fn new(qs: &[&'static Q]) -> Form {
        Form {
            qs: qs.to_vec(),
            tabs: qs.len() > 1,
            tab: 0,
            cursor: 0,
            choice: vec![None; qs.len()],
            ticks: qs.iter().map(|q| vec![false; q.options.len()]).collect(),
            text: vec![String::new(); qs.len()],
            text_chosen: vec![false; qs.len()],
            end: None,
            keys: Vec::new(),
        }
    }

    fn on_review(&self) -> bool {
        self.tab == self.qs.len()
    }

    fn n(&self) -> usize {
        self.qs[self.tab].options.len()
    }

    fn multi(&self) -> bool {
        !self.on_review() && self.qs[self.tab].multi
    }

    /// The last cursor position.
    fn last(&self) -> usize {
        if self.on_review() {
            1
        } else if self.multi() {
            self.n() + 1
        } else {
            self.n()
        }
    }

    fn answered(&self, i: usize) -> bool {
        if self.qs[i].multi {
            self.ticks[i].iter().any(|t| *t) || !self.text[i].is_empty()
        } else {
            self.choice[i].is_some() || self.text_chosen[i]
        }
    }

    /// Question `i`'s answer as the record keys it (and the review lists it).
    fn answer(&self, i: usize) -> String {
        let q = self.qs[i];
        if q.multi {
            let mut v: Vec<String> = q.options.iter().zip(&self.ticks[i]).filter(|(_, t)| **t).map(|(o, _)| o.0.to_owned()).collect();
            if !self.text[i].is_empty() {
                v.push(self.text[i].clone());
            }
            v.join(", ")
        } else if self.text_chosen[i] {
            self.text[i].clone()
        } else {
            q.options[self.choice[i].unwrap()].0.to_owned()
        }
    }

    /// The note sent with a single choice: the text left in its write-in row.
    fn note(&self, i: usize) -> Option<String> {
        (!self.qs[i].multi && !self.text_chosen[i] && !self.text[i].is_empty()).then(|| self.text[i].clone())
    }

    fn mark(&self, i: usize) -> &'static str {
        if self.cursor == i {
            "  ❯ "
        } else {
            "    "
        }
    }

    fn header(&self) -> String {
        if !self.tabs {
            return format!("  Ask · {}", self.qs[0].header);
        }
        let mut cells: Vec<String> = self.qs.iter().enumerate().map(|(i, q)| if self.answered(i) { format!("{} ✔", q.header) } else { q.header.to_owned() }).collect();
        cells.push("Submit".into());
        format!("  Ask {}", cells.iter().map(|c| format!(" {c} ")).collect::<Vec<_>>().join(" ")).trim_end().to_owned()
    }

    fn hint(&self) -> String {
        let switch = if self.tabs { vec![SWITCH] } else { Vec::new() };
        let parts: Vec<&str> = if self.on_review() {
            vec![NAV, SWITCH, "enter to select", ESC]
        } else if self.cursor == self.n() {
            vec![NAV, if self.multi() { "enter to confirm" } else { "enter to submit" }, VIM, ESC]
        } else if self.multi() && self.cursor == self.n() + 1 {
            vec![NAV, "enter to confirm", ESC]
        } else {
            [vec![NAV], switch, vec![if self.multi() { "space to toggle" } else { "enter to select" }, ESC]].concat()
        };
        format!("  {}", parts.join(" · "))
    }

    /// The form's rows, from its top rule to its last row.
    fn draw(&self) -> Vec<String> {
        let mut b = vec!["─".repeat(WIDTH), self.header(), String::new()];
        if self.on_review() {
            let width = self.qs.iter().map(|q| q.header.len() + 1).max().unwrap();
            for (i, q) in self.qs.iter().enumerate() {
                let pad = " ".repeat(width - q.header.len() - 1 + 2);
                if !self.answered(i) {
                    b.push(format!("  {}:{pad}Not answered", q.header));
                    continue;
                }
                let a = self.answer(i);
                let mut lines = a.split('\n');
                b.push(format!("  {}:{pad}{}", q.header, lines.next().unwrap()));
                b.extend(lines.map(|l| format!("{}{l}", " ".repeat(2 + width + 2))));
            }
            b.push(String::new());
            b.push(format!("{}1. Submit answers", self.mark(0)));
            b.push(format!("{}2. Cancel", self.mark(1)));
            b.extend([String::new(), self.hint()]);
            return b;
        }
        let (k, q, n) = (self.tab, self.qs[self.tab], self.n());
        b.push(format!("  {}", q.text));
        let lines: Vec<&str> = if self.text[k].is_empty() { Vec::new() } else { self.text[k].split('\n').collect() };
        if q.multi {
            for (i, (l, d)) in q.options.iter().enumerate() {
                b.push(format!("{}{}. [{}] {l}", self.mark(i), i + 1, if self.ticks[k][i] { '✔' } else { ' ' }));
                b.push(format!("           {d}"));
            }
            match lines.split_first() {
                None => b.push(format!("{}{}. [ ] Type something else", self.mark(n), n + 1)),
                Some((first, more)) => {
                    b.push(format!("{}{}. [✔] {first}", self.mark(n), n + 1));
                    b.extend(more.iter().map(|l| format!("           {l}")));
                }
            }
            let next = if !self.tabs {
                "Submit"
            } else if k + 1 < self.qs.len() {
                "Next"
            } else {
                panic!("the last tab of several questions taking several choices: not observed")
            };
            b.push(if self.cursor == n + 1 { format!("  ❯    {next}") } else { format!("       {next}") });
        } else {
            for (i, (l, d)) in q.options.iter().enumerate() {
                b.push(format!("{}{}. {l}{}", self.mark(i), i + 1, if self.choice[k] == Some(i) { " ✔" } else { "" }));
                b.push(format!("       {d}"));
            }
            match lines.split_first() {
                None => b.push(format!("{}{}. Type something else", self.mark(n), n + 1)),
                Some((first, more)) => {
                    b.push(format!("{}{}. {first}{}", self.mark(n), n + 1, if self.text_chosen[k] { " ✔" } else { "" }));
                    b.extend(more.iter().map(|l| format!("       {l}")));
                }
            }
        }
        b.extend([String::new(), self.hint()]);
        b
    }

    /// The screen: a masked transcript above the form.
    fn screen(&self) -> Screen {
        let form = self.draw();
        let mut rows: Vec<String> = vec![String::new(), "❯ xxxx xxx xxxxxxxxxxxxxxx xxxx xxxx xxx xxxxx".into(), String::new(), "⏺ xxxxx".into(), String::new()];
        while rows.len() + form.len() < 43 {
            rows.push(String::new());
        }
        rows.extend(form);
        Screen::from_text(&rows.join("\n"))
    }

    fn state(&self) -> ScreenState {
        if self.end.is_some() {
            return ScreenState::Unknown { why: "working" };
        }
        claude::read(&self.screen())
    }

    fn show(&mut self, t: usize) {
        self.tab = t;
        self.cursor = match t < self.qs.len() && !self.qs[t].multi {
            true if self.text_chosen[t] => self.qs[t].options.len(),
            true => self.choice[t].unwrap_or(0),
            false => 0,
        };
    }

    fn advance(&mut self) {
        if self.tabs {
            self.show(self.tab + 1);
        } else {
            self.send();
        }
    }

    fn send(&mut self) {
        self.end = Some(End::Sent((0..self.qs.len()).filter(|i| self.answered(*i)).map(|i| (self.qs[i].text.to_owned(), self.answer(i), self.note(i))).collect()));
    }

    fn press(&mut self, k: &str) {
        assert!(self.end.is_none(), "{k} pressed after the form ended");
        self.keys.push(k.to_owned());
        match k {
            "up" => self.cursor = self.cursor.saturating_sub(1),
            "down" => self.cursor = (self.cursor + 1).min(self.last()),
            "shift+tab" | "left" => {
                if self.tab > 0 {
                    self.show(self.tab - 1);
                }
            }
            "tab" | "right" => {
                if self.tabs && !self.on_review() {
                    self.show(self.tab + 1);
                }
            }
            "space" => {
                assert!(self.multi() && self.cursor < self.n(), "space off a several-choices option");
                let (k, c) = (self.tab, self.cursor);
                self.ticks[k][c] = !self.ticks[k][c];
            }
            "enter" if self.on_review() => {
                if self.cursor == 0 {
                    self.send();
                } else {
                    self.end = Some(End::Cancelled);
                }
            }
            "enter" => {
                let (k, n, c) = (self.tab, self.n(), self.cursor);
                if self.multi() {
                    assert_eq!(c, n + 1, "Enter on a several-choices question's option or text: not observed");
                    self.advance();
                } else if c < n {
                    self.choice[k] = Some(c);
                    self.text_chosen[k] = false;
                    self.advance();
                } else if !self.text[k].is_empty() {
                    self.choice[k] = None;
                    self.text_chosen[k] = true;
                    self.advance();
                }
                // Enter on the empty write-in row: nothing.
            }
            other => panic!("unexpected key {other}"),
        }
    }

    fn paste(&mut self, t: &str) {
        assert!(!self.on_review() && self.cursor == self.n(), "a paste off the write-in row");
        self.keys.push(format!("paste {t:?}"));
        self.text[self.tab].push_str(t);
    }

    fn sent(&self) -> Vec<(&str, &str)> {
        match &self.end {
            Some(End::Sent(v)) => v.iter().map(|(q, a, _)| (q.as_str(), a.as_str())).collect(),
            other => panic!("not sent: {other:?}"),
        }
    }
}

/// The walk on the simulated form as the source runs it: the keys the walk
/// asks for, a read after each; a screen still unchanged is the end.
fn drive(walk: &mut dyn Walk, f: &mut Form) -> Result<(), (NotSentReason, &'static str)> {
    for _ in 0..80 {
        match walk.next(&f.state()) {
            Move::Keys(keys) => keys.into_iter().for_each(|k| f.press(k)),
            Move::Type(t) => f.paste(&t),
            Move::Submit(k) => {
                f.press(k);
                return Ok(());
            }
            Move::Again => return Err(walk.stalled()),
            Move::Stop(r, m) => return Err((r, m)),
            Move::Done => return Ok(()),
        }
    }
    panic!("the walk does not end");
}

fn answer_walk(qs: &[&Q], answers: &[AnswerItem]) -> FormWalk {
    FormWalk::answer(&record(qs), answers, true).unwrap()
}

/// The form's rows of a written screen: from the rule above its header to
/// its last row.
fn written_form(name: &str) -> Vec<String> {
    let s = real_text(name);
    let header = (0..s.rows.len()).rev().find(|i| s.text(*i).starts_with("  Ask")).unwrap();
    let last = s.last_nonblank().unwrap();
    (header - 1..=last).map(|i| s.text(i).to_owned()).collect()
}

fn labels(d: &Dialog) -> Vec<&str> {
    d.options.iter().map(|o| o.label.as_str()).collect()
}

// ---------------------------------------------------------------------------
// The screens.

#[test]
fn every_screen_reads_the_same_with_and_without_styles() {
    for name in DRAWN.iter().chain(NARROW) {
        assert_eq!(real(name).plain(), real_text(name).plain(), "{name}");
        assert_eq!(claude::read(&real(name)), claude::read(&real_text(name)), "{name}");
    }
}

#[test]
fn the_simulated_form_draws_the_written_screens() {
    let mut cases: Vec<(&str, Form)> = Vec::new();
    let mut f = Form::new(&[&FRUIT]);
    cases.push(("ask346-fruit", f.clone()));
    f.cursor = 2;
    cases.push(("ask346-fruit-on-write-in", f.clone()));
    f.text[0] = "Mango".into();
    cases.push(("ask346-fruit-typed", f));

    let mut f = Form::new(&[&TOOLS]);
    cases.push(("ask346-tools", f.clone()));
    f.ticks[0][0] = true;
    f.cursor = 4;
    cases.push(("ask346-tools-on-submit", f));

    let mut f = Form::new(&[&DAY, &FOOD, &MODE]);
    cases.push(("ask346-day", f.clone()));
    f.choice[0] = Some(1);
    f.ticks[1][0] = true;
    f.show(1);
    cases.push(("ask346-food", f.clone()));
    f.cursor = 3;
    f.text[1] = "Mint leaves\nand lemon".into();
    cases.push(("ask346-food-two-lines", f.clone()));
    f.cursor = 4;
    cases.push(("ask346-food-on-next", f.clone()));
    f.show(2);
    f.cursor = 2;
    f.text[2] = "Turbo".into();
    cases.push(("ask346-mode-typed", f.clone()));
    f.text_chosen[2] = true;
    f.show(0);
    cases.push(("ask346-day-again", f.clone()));
    f.show(3);
    cases.push(("ask346-review", f));

    let mut f = Form::new(&[&DAY, &FOOD, &MODE]);
    f.ticks[1][0] = true;
    f.show(3);
    cases.push(("ask346-review-partial", f));

    let names: Vec<&str> = cases.iter().map(|(n, _)| *n).collect();
    assert_eq!(names, DRAWN, "every written screen is drawn");
    for (name, f) in &cases {
        assert_eq!(f.draw().join("\n"), written_form(name).join("\n"), "{name}");
        // The reader takes the drawn screen as it takes the written one.
        assert_eq!(dialog(f.state()), read(name), "{name}");
    }
}

#[test]
fn one_question() {
    let d = read("ask346-fruit");
    assert_eq!((d.kind, d.answer_in_terminal), (DialogKind::Question, None));
    assert_eq!((d.title.as_str(), d.question.as_deref()), ("Ask · Fruit", Some("Which fruit?")));
    assert_eq!(labels(&d), ["Apple", "Pear", "Type something else"]);
    assert_eq!(d.options[1].description.as_deref(), Some("Soft"));
    assert_eq!(d.options.iter().map(|o| o.takes_text).collect::<Vec<_>>(), [false, false, true]);
    assert_eq!((d.selected, d.on_submit), (Some(0), false));
    let p = d.pages.as_ref().unwrap();
    assert_eq!((p.names.as_slice(), p.answered.as_slice(), p.tabs), (&["Fruit".to_owned()][..], &[false][..], false));
    // The write-in row is the last option; there is no "Chat about this".
    assert_eq!((p.write_in, p.write_in_empty, p.declines, p.types_text), (Some(2), true, None, true));
    assert!(p.ticks.is_empty() && p.next_row.is_none() && !p.on_review);
    assert!(d.answerable());
    // The cursor on the write-in row: its placeholder faint after a
    // reversed first cell.
    let d = read("ask346-fruit-on-write-in");
    assert_eq!((d.selected, d.pages.as_ref().unwrap().write_in_empty), (Some(2), true));
    // Typed text shows in it.
    let d = read("ask346-fruit-typed");
    assert_eq!((labels(&d)[2], d.pages.as_ref().unwrap().write_in_empty, d.selected), ("Mango", false, Some(2)));
}

#[test]
fn one_question_that_takes_several_choices() {
    let d = read("ask346-tools");
    assert_eq!((d.kind, d.answer_in_terminal, d.question.as_deref()), (DialogKind::Question, None, Some("Which tools do you use?")));
    assert_eq!(labels(&d), ["Hammer", "Saw", "Glue", "Type something else"]);
    assert_eq!(d.options[0].description.as_deref(), Some("Heavy"));
    let p = d.pages.as_ref().unwrap();
    // No tabs: "Submit" under the options sends it.
    assert_eq!((p.names.as_slice(), p.tabs, p.next_row.as_deref()), (&["Tools".to_owned()][..], false, Some("Submit")));
    assert_eq!((p.ticks.as_slice(), p.write_in, p.write_in_empty), (&[false; 4][..], Some(3), true));
    assert!(d.answerable());
    let d = read("ask346-tools-on-submit");
    let p = d.pages.as_ref().unwrap();
    assert_eq!((d.selected, d.on_submit, p.ticks[0], d.answer_in_terminal), (None, true, true, None));
}

#[test]
fn several_questions_on_tabs() {
    let d = read("ask346-day");
    assert_eq!((d.kind, d.answer_in_terminal, d.question.as_deref()), (DialogKind::Question, None, Some("Which day?")));
    assert_eq!(labels(&d), ["Monday", "Friday", "Type something else"]);
    let p = d.pages.as_ref().unwrap();
    assert_eq!((p.names.clone(), p.answered.clone(), p.tabs), (vec!["Day".to_owned(), "Food".into(), "Mode".into()], vec![false; 3], true));
    assert_eq!((p.write_in, p.write_in_empty, p.declines), (Some(2), true, None));
    // A several-choices tab: ticks, "Next"; answered tabs marked "✔".
    let d = read("ask346-food");
    let p = d.pages.as_ref().unwrap();
    assert_eq!((p.answered.clone(), p.ticks.clone(), p.next_row.as_deref()), (vec![true, true, false], vec![true, false, false, false], Some("Next")));
    assert_eq!(labels(&d), ["Rice", "Beans", "Corn", "Type something else"]);
    // Two lines of text tick the write-in row.
    let d = read("ask346-food-two-lines");
    let p = d.pages.as_ref().unwrap();
    assert_eq!((labels(&d)[3], d.options[3].description.as_deref(), p.ticks[3], p.write_in_empty), ("Mint leaves", Some("and lemon"), true, false));
    let d = read("ask346-food-on-next");
    assert_eq!((d.selected, d.on_submit), (None, true));
    let d = read("ask346-mode-typed");
    assert_eq!((labels(&d)[2], d.selected), ("Turbo", Some(2)));
    // Shown again: the choice made earlier is marked "✔".
    let d = read("ask346-day-again");
    assert_eq!((d.chosen, d.selected, labels(&d)[1]), (Some(1), Some(1), "Friday"));
    assert_eq!(d.pages.as_ref().unwrap().answered, [true, true, true]);
}

#[test]
fn the_review_tab() {
    let d = read("ask346-review");
    let p = d.pages.as_ref().unwrap();
    assert!(p.on_review && !p.unanswered);
    assert_eq!((p.submit, d.selected, d.question.as_deref()), (Some(0), Some(0), None));
    assert_eq!(labels(&d), ["Submit answers", "Cancel"]);
    let rows: Vec<(&str, &str)> = p.review.iter().map(|r| (r.question.as_str(), r.answer.as_str())).collect();
    assert_eq!(rows, [("Day", "Friday"), ("Food", "Rice, Mint leaves and lemon"), ("Mode", "Turbo")]);
    // Questions without an answer: "Not answered".
    let p = read("ask346-review-partial").pages.unwrap();
    assert!(p.on_review && p.unanswered);
    assert_eq!((p.review.len(), p.review[0].answer.as_str(), p.answered.clone()), (1, "Rice", vec![false, true, false]));
}

/// A narrow pane: the hint row loses its first parts ("esc to cancel" alone
/// at 34 columns and less), the write-in row's hint wraps over two or three
/// rows, the tabs wrap, a long question is drawn after a faint `│`.
#[test]
fn narrow_panes() {
    for name in ["ask346-mode-w60", "ask346-mode-w40", "ask346-mode-w28"] {
        let d = read(name);
        let p = d.pages.as_ref().unwrap();
        assert_eq!((p.names.clone(), p.answered.clone()), (vec!["Day".to_owned(), "Food".into(), "Mode".into()], vec![true; 3]), "{name}");
        assert_eq!((labels(&d), d.chosen, d.selected), (vec!["Fast", "Safe", "Turbo"], Some(2), Some(0)), "{name}");
        assert_eq!(d.question.as_deref(), Some("Which mode?"), "{name}");
    }
    for name in ["ask346-tea-on-write-in-w50", "ask346-tea-on-write-in-w28"] {
        let d = read(name);
        assert_eq!((labels(&d), d.selected, d.pages.as_ref().unwrap().write_in_empty), (vec!["Green", "Black", "Type something else"], Some(2), true), "{name}");
        assert_eq!(pages::offer(&d, &record(&[&TEA])), Ok(()), "{name}");
    }
    let d = read("ask346-plan-w34");
    assert_eq!(d.question.as_deref(), Some(PLAN.text));
    assert_eq!(d.options[0].description.as_deref(), Some(PLAN.options[0].1));
    assert_eq!(pages::offer(&d, &record(&[&PLAN])), Ok(()));
}

#[test]
fn forms_are_offered_with_the_records_questions() {
    let three = record(&[&DAY, &FOOD, &MODE]);
    for name in ["ask346-day", "ask346-food", "ask346-food-on-next", "ask346-mode-typed", "ask346-day-again", "ask346-review", "ask346-review-partial", "ask346-mode-w28"] {
        assert_eq!(pages::offer(&read(name), &three), Ok(()), "{name}");
    }
    assert_eq!(pages::offer(&read("ask346-fruit"), &record(&[&FRUIT])), Ok(()));
    assert_eq!(pages::offer(&read("ask346-tools"), &record(&[&TOOLS])), Ok(()));
    // Other questions, a question of another kind, another review.
    assert_eq!(pages::offer(&read("ask346-day"), &record(&[&DAY, &FOOD])), Err("question_not_in_record"));
    assert_eq!(pages::offer(&read("ask346-tools"), &record(&[&FRUIT])), Err("question_not_in_record"));
    let mut single = three.clone();
    single[1].multi_select = Some(false);
    assert_eq!(pages::offer(&read("ask346-food"), &single), Err("question_not_in_record"));
    let mut renamed = three;
    renamed[2].header = Some("Speed".into());
    assert_eq!(pages::offer(&read("ask346-review"), &renamed), Err("question_not_in_record"));
}

// ---------------------------------------------------------------------------
// Walks.

/// An option on a single-choice question, an option and two lines of text
/// on a several-choices one, text on the last; checked on the review, then
/// sent.
#[test]
fn three_questions_of_every_kind() {
    let qs = [&DAY, &FOOD, &MODE];
    let answers = [ans(0, &[1], None), ans(1, &[0], Some("Mint leaves\nand lemon")), ans(2, &[], Some("Turbo"))];
    let mut walk = answer_walk(&qs, &answers);
    // The first step on the written screen.
    assert_eq!(walk.clone().next(&claude::read(&real("ask346-day"))), Move::Keys(vec!["down"]));
    let mut f = Form::new(&qs);
    drive(&mut walk, &mut f).unwrap();
    assert_eq!(
        f.keys,
        ["down", "enter", "space", "down", "down", "down", "paste \"Mint leaves\\nand lemon\"", "down", "enter", "down", "down", "paste \"Turbo\"", "enter", "enter"]
    );
    assert_eq!(f.sent(), [("Which day?", "Friday"), ("Which foods?", "Rice, Mint leaves\nand lemon"), ("Which mode?", "Turbo")]);
}

/// One question, single choice: Enter on the choice sends it.
#[test]
fn one_question_is_sent_by_enter() {
    let qs = [&FRUIT];
    let mut walk = answer_walk(&qs, &picks(&[1]));
    let mut f = Form::new(&qs);
    drive(&mut walk, &mut f).unwrap();
    assert_eq!(f.keys, ["down", "enter"]);
    assert_eq!(f.sent(), [("Which fruit?", "Pear")]);
    let mut walk = answer_walk(&qs, &[ans(0, &[], Some("Mango"))]);
    let mut f = Form::new(&qs);
    drive(&mut walk, &mut f).unwrap();
    assert_eq!(f.keys, ["down", "down", "paste \"Mango\"", "enter"]);
    assert_eq!(f.sent(), [("Which fruit?", "Mango")]);
    // On the written screen with the text typed: Enter sends.
    let mut walk = answer_walk(&qs, &[ans(0, &[], Some("Mango"))]);
    assert_eq!(walk.next(&claude::read(&real("ask346-fruit-typed"))), Move::Submit("enter"));
}

/// One question that takes several choices: no review, Enter on "Submit"
/// sends it.
#[test]
fn one_question_with_several_choices_is_sent_from_its_submit_row() {
    let qs = [&TOOLS];
    let mut walk = answer_walk(&qs, &[ans(0, &[0, 2], Some("Tape"))]);
    let mut f = Form::new(&qs);
    drive(&mut walk, &mut f).unwrap();
    assert_eq!(f.keys, ["space", "down", "down", "space", "down", "paste \"Tape\"", "down", "enter"]);
    assert_eq!(f.sent(), [("Which tools do you use?", "Hammer, Glue, Tape")]);
    // On the written screen, the cursor on "Submit" with the choice ticked.
    let mut walk = answer_walk(&qs, &[ans(0, &[0], None)]);
    assert_eq!(walk.next(&claude::read(&real("ask346-tools-on-submit"))), Move::Submit("enter"));
}

/// Answers given in the terminal first: the walk goes back to the first
/// question (Shift+Tab) and sets each again.
#[test]
fn answers_given_in_the_terminal_are_set_again() {
    let qs = [&DAY, &FOOD, &MODE];
    let mut f = Form::new(&qs);
    f.choice[0] = Some(0);
    f.ticks[1][1] = true;
    f.choice[2] = Some(1);
    f.show(3);
    let mut walk = answer_walk(&qs, &picks(&[1, 0, 0]));
    drive(&mut walk, &mut f).unwrap();
    assert_eq!(f.keys, ["shift+tab", "shift+tab", "shift+tab", "down", "enter", "space", "down", "space", "down", "down", "down", "enter", "up", "enter", "enter"]);
    assert_eq!(f.sent(), [("Which day?", "Friday"), ("Which foods?", "Rice"), ("Which mode?", "Fast")]);
    // The written review with questions unanswered: back to the last one.
    let mut walk = answer_walk(&qs, &picks(&[1, 0, 0]));
    assert_eq!(walk.next(&claude::read(&real("ask346-review-partial"))), Move::Keys(vec!["shift+tab"]));
}

/// Text typed in the terminal into a single-choice question's write-in row
/// goes with an option chosen by Enter, as a note: the walk does not choose
/// an option then, nothing is pressed.
#[test]
fn text_left_in_the_write_in_row_stops_the_walk() {
    // What 2.1.346 does.
    let mut f = Form::new(&[&FRUIT]);
    f.text[0] = "Kiwi".into();
    f.press("down");
    f.press("enter");
    assert_eq!(f.end, Some(End::Sent(vec![("Which fruit?".into(), "Pear".into(), Some("Kiwi".into()))])));
    // The walk.
    let mut f = Form::new(&[&FRUIT]);
    f.text[0] = "Kiwi".into();
    let mut walk = answer_walk(&[&FRUIT], &picks(&[1]));
    assert!(matches!(drive(&mut walk, &mut f), Err((NotSentReason::AnswerInTerminal, _))));
    assert!(f.keys.is_empty() && f.end.is_none());
    // On a several-choices question too (the text is one more choice).
    let mut f = Form::new(&[&TOOLS]);
    f.text[0] = "Tape".into();
    let mut walk = answer_walk(&[&TOOLS], &[ans(0, &[0], None)]);
    assert!(matches!(drive(&mut walk, &mut f), Err((NotSentReason::AnswerInTerminal, _))));
    assert!(f.keys.is_empty());
}

/// There is no "Chat about this": a decline is not offered, and a walk that
/// asks for one stops before any key.
#[test]
fn no_option_ends_the_form_without_the_answers() {
    for name in DRAWN.iter().chain(NARROW) {
        assert_eq!(read(name).pages.unwrap().declines, None, "{name}");
    }
    let mut walk = FormWalk::decline(&record(&[&FRUIT]));
    assert!(matches!(walk.next(&claude::read(&real("ask346-fruit"))), Move::Stop(NotSentReason::OptionGone, _)));
}
