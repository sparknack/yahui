//! Claude Code's AskUserQuestion answered from Yahui (`Request.answer_by:
//! questions`): the reader (`screen::claude`), the offer check against the
//! record's questions and the walk that answers the form
//! (`screen::pages::FormWalk`), for every kind of question: one or several,
//! one choice or several, typed text, and "Chat about this".
//!
//! The captures `tests/fixtures/screens/claude/ask-*` are Claude Code
//! 2.1.332 in a test session (tmux at 119 columns; the transcript
//! above each form masked, the questions written for the test). The
//! simulated form below does what the captures show Claude Code doing, and
//! draws its screens in the same layout: every state captured is checked
//! equal to the capture (`the_simulated_form_draws_the_captured_screens`).

use std::path::Path;
use yahui_agents::screen::pages::{self, FormWalk};
use yahui_agents::screen::{claude, Dialog, DialogKind, Move, Screen, ScreenState, Walk};
use yahui_protocol::agent::{AnswerItem, NotSentReason, OptionId, Question, QuestionId, QuestionOption};

fn path(name: &str, ext: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/screens/claude").join(format!("{name}.{ext}"))
}

/// A capture as Herdr reads it (styles kept).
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

const CAPTURES: &[&str] = &[
    "ask-layers",
    "ask-layers-ticked",
    "ask-layers-on-write-in",
    "ask-layers-typed",
    "ask-layers-two-lines",
    "ask-layers-on-next",
    "ask-agent",
    "ask-agent-typed",
    "ask-checks",
    "ask-agent-again",
    "ask-review",
    "ask-review-unanswered",
    "ask-review-partial",
    "ask-size-on-chat",
    "ask-tools",
    "ask-tools-typed",
    "ask-tools-on-submit",
    "ask-tools-review",
    "ask-fruit",
    "ask-fruit-on-write-in",
    "ask-fruit-typed",
    "ask-tea-on-chat",
    "ask-note-two-lines",
    "ask-day-again",
    "ask-food-again",
    "ask-day-food-review",
    "ask-extras",
    "ask-extras-two-lines",
    "ask-extras-on-submit",
    "ask-extras-review",
    "ask-pick-on-next",
    "ask-last-pick-unanswered",
];

// ---------------------------------------------------------------------------
// The questions of the captures, and the record's questions as the Claude
// Code reader takes them from the tool call (`claude.rs` `questions()`: ids
// `q<i>`, options `q<i>o<j>`, free text always accepted).

#[derive(Debug)]
struct Q {
    header: &'static str,
    text: &'static str,
    multi: bool,
    options: &'static [(&'static str, &'static str)],
}

const LAYERS: Q = Q {
    header: "Layers",
    text: "Which layers should change?",
    multi: true,
    options: &[("Adapter", "Screen reader and keys"), ("Protocol", "Fields and actions"), ("Page", "The question card")],
};
const AGENT: Q = Q { header: "Agent", text: "Which agent goes first?", multi: false, options: &[("Alpha", "The first one"), ("Beta", "The second one")] };
const CHECKS: Q = Q { header: "Checks", text: "How is it verified?", multi: false, options: &[("Unit tests", "Fixtures only"), ("By hand", "A real run")] };
const COLOUR: Q = Q { header: "Colour", text: "Which colour?", multi: false, options: &[("Red", "Warm"), ("Blue", "Cool")] };
const SIZE: Q = Q { header: "Size", text: "Which size?", multi: false, options: &[("Small", "Fits"), ("Large", "Roomy")] };
const TOOLS: Q = Q { header: "Tools", text: "Which tools do you use?", multi: true, options: &[("Hammer", "Heavy"), ("Saw", "Sharp"), ("Glue", "Sticky")] };
const FRUIT: Q = Q { header: "Fruit", text: "Which fruit?", multi: false, options: &[("Apple", "Crisp"), ("Pear", "Soft")] };
const TEA: Q = Q { header: "Tea", text: "Which tea?", multi: false, options: &[("Green", "Light"), ("Black", "Strong")] };
const NOTE: Q = Q { header: "Note", text: "Any note?", multi: false, options: &[("None", "Nothing to add"), ("Later", "Ask again later")] };
const DAY: Q = Q { header: "Day", text: "Which day?", multi: false, options: &[("Monday", "Start"), ("Friday", "End")] };
const FOOD: Q = Q { header: "Food", text: "Which foods?", multi: true, options: &[("Rice", "Grain"), ("Beans", "Legume"), ("Corn", "Maize")] };
const MODE: Q = Q { header: "Mode", text: "Which mode?", multi: false, options: &[("Fast", "Quick"), ("Safe", "Careful")] };
const EXTRAS: Q = Q { header: "Extras", text: "Which extras?", multi: true, options: &[("Logs", "More output"), ("Docs", "Notes")] };
const PICK: Q = Q { header: "Pick", text: "Which ones?", multi: true, options: &[("One", "First"), ("Two", "Second")] };
const LAST: Q = Q { header: "Last", text: "Which last?", multi: false, options: &[("Yes", "Agree"), ("No", "Disagree")] };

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
// The form as Claude Code 2.1.332 draws it and takes keys, simulated.

#[derive(Debug, Clone, PartialEq)]
enum End {
    /// The answers sent: each answered question and its answer as the
    /// record keys it.
    Sent(Vec<(String, String)>),
    /// Cancel on the review, or Enter on an empty write-in row: the turn
    /// stops.
    Cancelled,
    /// "Chat about this".
    Declined,
}

#[derive(Debug, Clone)]
struct Form {
    qs: Vec<&'static Q>,
    /// Drawn with tabs and a review (several questions, or one that takes
    /// several choices).
    tabs: bool,
    /// The question shown; `qs.len()`: the review.
    tab: usize,
    /// The cursor in ↑/↓ order: the options, the write-in row, "Next" /
    /// "Submit" (several choices), "Chat about this".
    cursor: usize,
    /// The cursor has been on the write-in row since the page showed (the
    /// hint then offers Vim).
    vim: bool,
    choice: Vec<Option<usize>>,
    ticks: Vec<Vec<bool>>,
    text: Vec<String>,
    /// A single-choice question's answer is its text.
    text_chosen: Vec<bool>,
    end: Option<End>,
    keys: Vec<String>,
    /// Enter on a question does nothing.
    stuck: bool,
    /// A paste does not land.
    deaf: bool,
}

const RULE_WIDTH: usize = 119;

fn rule() -> String {
    "─".repeat(RULE_WIDTH)
}

impl Form {
    fn new(qs: &[&'static Q]) -> Form {
        Form {
            qs: qs.to_vec(),
            tabs: qs.len() > 1 || qs[0].multi,
            tab: 0,
            cursor: 0,
            vim: false,
            choice: vec![None; qs.len()],
            ticks: qs.iter().map(|q| vec![false; q.options.len()]).collect(),
            text: vec![String::new(); qs.len()],
            text_chosen: vec![false; qs.len()],
            end: None,
            keys: Vec::new(),
            stuck: false,
            deaf: false,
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
            self.n() + 2
        } else {
            self.n() + 1
        }
    }

    fn chat(&self) -> usize {
        self.last()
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

    fn mark(&self, i: usize) -> &'static str {
        if self.cursor == i {
            "❯ "
        } else {
            "  "
        }
    }

    fn header(&self) -> String {
        if !self.tabs {
            return format!(" ☐ {}", self.qs[0].header);
        }
        let tabs: Vec<String> = self.qs.iter().enumerate().map(|(i, q)| format!("{} {}", if self.answered(i) { '☒' } else { '☐' }, q.header)).collect();
        format!("←  {}  ✔ Submit  →", tabs.join("  "))
    }

    /// The form's rows, from its top rule to its last row.
    fn draw(&self) -> Vec<String> {
        let mut b = vec![rule(), self.header(), String::new()];
        if self.on_review() {
            b.extend(["Review your answers".to_owned(), String::new()]);
            let answered: Vec<usize> = (0..self.qs.len()).filter(|i| self.answered(*i)).collect();
            if answered.len() < self.qs.len() {
                b.extend(["⚠ Some questions are unanswered".to_owned(), String::new()]);
            }
            for i in &answered {
                b.push(format!(" ● {}", self.qs[*i].text));
                let a = self.answer(*i);
                let mut lines = a.split('\n');
                b.push(format!("   → {}", lines.next().unwrap()));
                b.extend(lines.map(|l| format!("   {l}")));
            }
            if !answered.is_empty() {
                b.push(String::new());
            }
            b.push(format!("{}1. Submit answers", self.mark(0)));
            b.push(format!("{}2. Cancel", self.mark(1)));
            return b;
        }
        let (k, q, n) = (self.tab, self.qs[self.tab], self.n());
        b.extend([q.text.to_owned(), String::new()]);
        let lines: Vec<&str> = if self.text[k].is_empty() { Vec::new() } else { self.text[k].split('\n').collect() };
        if q.multi {
            for (i, (l, d)) in q.options.iter().enumerate() {
                b.push(format!("{}{}. [{}] {l}", self.mark(i), i + 1, if self.ticks[k][i] { '✔' } else { ' ' }));
                b.push(format!("         {d}"));
            }
            match lines.split_first() {
                None => b.push(format!("{}{}. [ ] Type something", self.mark(n), n + 1)),
                Some((first, more)) => {
                    b.push(format!("{}{}. [✔] {first}", self.mark(n), n + 1));
                    b.extend(more.iter().map(|l| format!("         {l}")));
                }
            }
            let next = if k + 1 < self.qs.len() { "Next" } else { "Submit" };
            b.push(if self.cursor == n + 1 { format!("❯    {next}") } else { format!("     {next}") });
        } else {
            for (i, (l, d)) in q.options.iter().enumerate() {
                b.push(format!("{}{}. {l}{}", self.mark(i), i + 1, if self.choice[k] == Some(i) { " ✔" } else { "" }));
                b.push(format!("     {d}"));
            }
            match lines.split_first() {
                None => b.push(format!("{}{}. Type something.", self.mark(n), n + 1)),
                Some((first, more)) => {
                    b.push(format!("{}{}. {first}{}", self.mark(n), n + 1, if self.text_chosen[k] { " ✔" } else { "" }));
                    b.extend(more.iter().map(|l| format!("     {l}")));
                }
            }
        }
        b.push(rule());
        b.push(format!("{}{}. Chat about this", self.mark(self.chat()), n + 2));
        b.push(String::new());
        let nav = if self.tabs && self.qs.len() > 1 { "Tab/Arrow keys" } else { "↑/↓" };
        let vim = if self.vim { "ctrl+g to edit in Vim · " } else { "" };
        b.push(format!("Enter to select · {nav} to navigate · {vim}Esc to cancel"));
        b
    }

    /// The screen: a masked transcript above the form.
    fn screen(&self) -> Screen {
        let form = self.draw();
        let mut rows: Vec<String> = vec![String::new(), "❯ xxxx xxx xxxxxxxxxxxxxxx xxxx xxxx xxx xxxxx".into(), String::new(), "⏺ xxxxx".into(), String::new()];
        while rows.len() + form.len() < 45 {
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
        self.vim = false;
        self.cursor = if t < self.qs.len() && !self.qs[t].multi { self.choice[t].unwrap_or(0) } else { 0 };
    }

    fn advance(&mut self) {
        if self.tabs {
            self.show(self.tab + 1);
        } else {
            self.send();
        }
    }

    fn send(&mut self) {
        self.end = Some(End::Sent((0..self.qs.len()).filter(|i| self.answered(*i)).map(|i| (self.qs[i].text.to_owned(), self.answer(i))).collect()));
    }

    fn press(&mut self, k: &str) {
        assert!(self.end.is_none(), "{k} pressed after the form ended");
        self.keys.push(k.to_owned());
        match k {
            "up" => self.cursor = self.cursor.saturating_sub(1),
            "down" => self.cursor = (self.cursor + 1).min(self.last()),
            "shift+tab" => {
                if self.tab > 0 {
                    self.show(self.tab - 1);
                }
            }
            "tab" => {
                if self.tabs && !self.on_review() {
                    self.show(self.tab + 1);
                }
            }
            "space" => {
                assert!(self.multi() && self.cursor < self.n(), "space off a several-choices option");
                let (k, c) = (self.tab, self.cursor);
                self.ticks[k][c] = !self.ticks[k][c];
            }
            "enter" if self.on_review() => self.end = Some(if self.cursor == 0 { End::Sent(Vec::new()) } else { End::Cancelled }),
            "enter" => {
                let (k, n, c) = (self.tab, self.n(), self.cursor);
                if c == self.chat() {
                    self.end = Some(End::Declined);
                } else if c == n && self.text[k].is_empty() {
                    // Enter on the empty write-in row cancels the form.
                    self.end = Some(End::Cancelled);
                } else if self.stuck {
                } else if self.multi() {
                    if c < n {
                        self.ticks[k][c] = !self.ticks[k][c];
                    } else if c == n + 1 {
                        self.advance();
                    } else {
                        panic!("Enter on a several-choices question's text: not observed");
                    }
                } else {
                    if c < n {
                        self.choice[k] = Some(c);
                        self.text_chosen[k] = false;
                    } else {
                        self.choice[k] = None;
                        self.text_chosen[k] = true;
                    }
                    self.advance();
                }
            }
            other => panic!("unexpected key {other}"),
        }
        if !self.on_review() && self.end.is_none() && self.cursor == self.n() {
            self.vim = true;
        }
        // Submit answers: the record (the review's "Submit answers").
        if self.end == Some(End::Sent(Vec::new())) {
            self.send();
        }
    }

    fn paste(&mut self, t: &str) {
        assert!(!self.on_review() && self.cursor == self.n(), "a paste off the write-in row");
        self.keys.push(format!("paste {t:?}"));
        if !self.deaf {
            self.text[self.tab].push_str(t);
        }
    }

    fn sent(&self) -> Vec<(&str, &str)> {
        match &self.end {
            Some(End::Sent(v)) => v.iter().map(|(q, a)| (q.as_str(), a.as_str())).collect(),
            other => panic!("not sent: {other:?}"),
        }
    }
}

/// The walk on the simulated form as the source runs it: the keys the walk
/// asks for, a read after each; a screen still unchanged is the end (the
/// source gives up after its wait).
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

// ---------------------------------------------------------------------------
// The captures.

/// The form's rows of a capture: from the rule above its header to its last
/// row.
fn captured_form(name: &str) -> Vec<String> {
    let s = real_text(name);
    let header = (0..s.rows.len()).rev().find(|i| s.text(*i).starts_with('←') || s.text(*i).starts_with(" ☐")).unwrap();
    let last = s.last_nonblank().unwrap();
    (header - 1..=last).map(|i| s.text(i).to_owned()).collect()
}

#[test]
fn every_capture_reads_the_same_with_and_without_styles() {
    for name in CAPTURES {
        assert_eq!(claude::read(&real(name)), claude::read(&real_text(name)), "{name}");
        assert_eq!(real(name).plain(), real_text(name).plain(), "{name}");
    }
}

#[test]
fn the_simulated_form_draws_the_captured_screens() {
    let three = [&LAYERS, &AGENT, &CHECKS];
    let mut cases: Vec<(&str, Form)> = Vec::new();
    let mut f = Form::new(&three);
    cases.push(("ask-layers", f.clone()));
    f.ticks[0][0] = true;
    cases.push(("ask-layers-ticked", f.clone()));
    f.ticks[0] = vec![false, true, true];
    f.cursor = 3;
    f.vim = true;
    cases.push(("ask-layers-on-write-in", f.clone()));
    f.text[0] = "Docs too".into();
    cases.push(("ask-layers-typed", f.clone()));
    f.text[0] = "Docs too and notes\nsecond line".into();
    cases.push(("ask-layers-two-lines", f.clone()));
    // Typed in tmux, the line break was a CR: the row shows it joined.
    f.text[0] = "Docs too and notessecond line".into();
    f.cursor = 4;
    cases.push(("ask-layers-on-next", f.clone()));
    f.show(1);
    cases.push(("ask-agent", f.clone()));
    f.text[1] = "Gamma first".into();
    f.cursor = 2;
    f.vim = true;
    cases.push(("ask-agent-typed", f.clone()));
    f.text_chosen[1] = true;
    f.show(2);
    cases.push(("ask-checks", f.clone()));
    let mut back = f.clone();
    back.show(1);
    cases.push(("ask-agent-again", back));
    f.choice[2] = Some(1);
    f.show(3);
    cases.push(("ask-review", f.clone()));

    let mut f = Form::new(&[&COLOUR, &SIZE]);
    f.show(2);
    cases.push(("ask-review-unanswered", f.clone()));
    f.choice[0] = Some(0);
    cases.push(("ask-review-partial", f.clone()));
    f.show(1);
    f.cursor = 3;
    f.vim = true;
    cases.push(("ask-size-on-chat", f.clone()));

    let mut f = Form::new(&[&TOOLS]);
    cases.push(("ask-tools", f.clone()));
    f.ticks[0] = vec![true, false, true];
    f.text[0] = "Tape".into();
    f.cursor = 3;
    f.vim = true;
    cases.push(("ask-tools-typed", f.clone()));
    f.cursor = 4;
    cases.push(("ask-tools-on-submit", f.clone()));
    f.show(1);
    cases.push(("ask-tools-review", f.clone()));

    let mut f = Form::new(&[&FRUIT]);
    cases.push(("ask-fruit", f.clone()));
    f.cursor = 2;
    f.vim = true;
    cases.push(("ask-fruit-on-write-in", f.clone()));
    f.text[0] = "Mango".into();
    cases.push(("ask-fruit-typed", f.clone()));
    let mut f = Form::new(&[&TEA]);
    f.cursor = 3;
    f.vim = true;
    cases.push(("ask-tea-on-chat", f.clone()));
    let mut f = Form::new(&[&NOTE]);
    f.cursor = 2;
    f.vim = true;
    f.text[0] = "first line of a longer note that goes on and on so that it has to wrap somewhere in the dialog row at this width\nsecond line".into();
    cases.push(("ask-note-two-lines", f));

    let mut f = Form::new(&[&DAY, &FOOD]);
    f.choice[0] = Some(1);
    f.ticks[1] = vec![true, false, true];
    f.show(0);
    cases.push(("ask-day-again", f.clone()));
    f.choice[0] = Some(0);
    f.show(1);
    cases.push(("ask-food-again", f.clone()));
    f.show(2);
    cases.push(("ask-day-food-review", f));

    let mut f = Form::new(&[&MODE, &EXTRAS]);
    f.choice[0] = Some(0);
    f.show(1);
    cases.push(("ask-extras", f.clone()));
    f.ticks[1][0] = true;
    f.text[1] = "one\ntwo".into();
    f.cursor = 2;
    f.vim = true;
    cases.push(("ask-extras-two-lines", f.clone()));
    f.cursor = 3;
    cases.push(("ask-extras-on-submit", f.clone()));
    f.show(2);
    cases.push(("ask-extras-review", f));

    let mut f = Form::new(&[&PICK, &LAST]);
    f.cursor = 3;
    f.vim = true;
    cases.push(("ask-pick-on-next", f.clone()));
    f.show(1);
    cases.push(("ask-last-pick-unanswered", f));

    let names: Vec<&str> = cases.iter().map(|(n, _)| *n).collect();
    assert_eq!(names, CAPTURES, "every capture is drawn");
    for (name, f) in &cases {
        assert_eq!(f.draw().join("\n"), captured_form(name).join("\n"), "{name}");
        // The reader takes the drawn screen as it takes the capture.
        assert_eq!(dialog(f.state()), read(name), "{name}");
    }
}

#[test]
fn a_question_that_takes_several_choices() {
    let d = read("ask-layers");
    assert_eq!((d.kind, d.answer_in_terminal), (DialogKind::Question, None));
    assert_eq!(d.question.as_deref(), Some("Which layers should change?"));
    let labels: Vec<&str> = d.options.iter().map(|o| o.label.as_str()).collect();
    assert_eq!(labels, ["Adapter", "Protocol", "Page", "Type something", "Chat about this"]);
    assert_eq!(d.options[0].description.as_deref(), Some("Screen reader and keys"));
    let takes: Vec<bool> = d.options.iter().map(|o| o.takes_text).collect();
    assert_eq!(takes, [false, false, false, true, false]);
    assert_eq!((d.selected, d.on_submit), (Some(0), false));
    let p = d.pages.as_ref().unwrap();
    assert_eq!((p.names.clone(), p.answered.clone(), p.tabs), (vec!["Layers".to_owned(), "Agent".into(), "Checks".into()], vec![false; 3], true));
    assert_eq!((p.ticks.as_slice(), p.next_row.as_deref()), (&[false; 5][..], Some("Next")));
    assert_eq!((p.write_in, p.write_in_empty, p.declines, p.types_text), (Some(3), true, Some(4), true));
    assert!(!p.on_review && p.review.is_empty());
    assert!(d.answerable());

    let d = read("ask-layers-ticked");
    let p = d.pages.as_ref().unwrap();
    assert_eq!((p.ticks[0], p.answered[0]), (true, true));
    // The write-in row with the cursor on it: its placeholder is faint
    // after a reversed first cell.
    let d = read("ask-layers-on-write-in");
    assert_eq!((d.selected, d.pages.as_ref().unwrap().write_in_empty), (Some(3), true));
    // Typed text ticks the row and shows in it.
    let d = read("ask-layers-typed");
    let p = d.pages.as_ref().unwrap();
    assert_eq!((d.options[3].label.as_str(), p.write_in_empty, p.ticks[3]), ("Docs too", false, true));
    let d = read("ask-layers-two-lines");
    assert_eq!((d.options[3].label.as_str(), d.options[3].description.as_deref()), ("Docs too and notes", Some("second line")));
    // The cursor on "Next".
    let d = read("ask-layers-on-next");
    assert_eq!((d.selected, d.on_submit, d.answer_in_terminal), (None, true, None));
    // One question that takes several choices: "Submit" under its options.
    let d = read("ask-tools");
    let p = d.pages.as_ref().unwrap();
    assert_eq!((p.names.as_slice(), p.tabs, p.next_row.as_deref()), (&["Tools".to_owned()][..], true, Some("Submit")));
    assert!(d.answerable());
    // The earlier captures read the same way.
    for name in ["question-multiselect", "question-multiselect-toggled"] {
        let d = dialog(claude::read(&real_text(name)));
        assert_eq!((d.answer_in_terminal, d.pages.as_ref().map(|p| p.write_in)), (None, Some(Some(3))), "{name}");
    }
}

#[test]
fn single_choice_pages_and_the_choice_made_earlier() {
    let d = read("ask-agent");
    let p = d.pages.as_ref().unwrap();
    assert_eq!(p.answered, [true, false, false]);
    assert!(p.ticks.is_empty() && p.next_row.is_none());
    assert_eq!((p.write_in, p.write_in_empty, p.declines), (Some(2), true, Some(3)));
    assert_eq!(d.options[2].label, "Type something.");
    let d = read("ask-agent-typed");
    assert_eq!((d.options[2].label.as_str(), d.pages.as_ref().unwrap().write_in_empty, d.selected), ("Gamma first", false, Some(2)));
    // Shown again: the answer chosen is marked "✔", the cursor at 1.
    let d = read("ask-agent-again");
    assert_eq!((d.chosen, d.selected, d.options[2].label.as_str()), (Some(2), Some(0), "Gamma first"));
    let d = read("ask-day-again");
    assert_eq!((d.chosen, d.selected, d.options[1].label.as_str()), (Some(1), Some(1), "Friday"));
    // One single-choice question: no tabs, no review.
    let d = read("ask-fruit");
    let p = d.pages.as_ref().unwrap();
    assert_eq!((p.names.as_slice(), p.tabs, p.write_in, p.declines), (&["Fruit".to_owned()][..], false, Some(2), Some(3)));
    assert_eq!(d.title, "☐ Fruit");
    assert!(d.answerable());
    let d = read("ask-fruit-typed");
    assert_eq!((d.options[2].label.as_str(), d.pages.as_ref().unwrap().write_in_empty), ("Mango", false));
    let d = read("ask-note-two-lines");
    assert_eq!(d.options[2].description.as_deref(), Some("second line"));
    // The earlier capture (Herdr's read, RGB gray placeholder).
    let d = dialog(claude::read(&real("question-single")));
    let p = d.pages.as_ref().unwrap();
    assert_eq!((p.write_in, p.write_in_empty, p.declines), (Some(3), true, Some(4)));
}

#[test]
fn the_review_tab() {
    let d = read("ask-review");
    let p = d.pages.as_ref().unwrap();
    assert!(p.on_review && !p.unanswered);
    assert_eq!((p.submit, d.selected), (Some(0), Some(0)));
    let labels: Vec<&str> = d.options.iter().map(|o| o.label.as_str()).collect();
    assert_eq!(labels, ["Submit answers", "Cancel"]);
    let rows: Vec<(&str, &str)> = p.review.iter().map(|r| (r.question.as_str(), r.answer.as_str())).collect();
    assert_eq!(
        rows,
        [
            ("Which layers should change?", "Protocol, Page, Docs too and notessecond line"),
            ("Which agent goes first?", "Gamma first"),
            ("How is it verified?", "By hand")
        ]
    );
    // An answer on two rows.
    let p = read("ask-extras-review").pages.unwrap();
    assert_eq!(p.review[1].answer, "Logs, one two");
    // Unanswered questions.
    let p = read("ask-review-unanswered").pages.unwrap();
    assert!(p.on_review && p.unanswered && p.review.is_empty());
    let p = read("ask-review-partial").pages.unwrap();
    assert_eq!((p.unanswered, p.review.len(), p.answered.clone()), (true, 1, vec![true, false]));
}

#[test]
fn chat_about_this_takes_no_text() {
    for name in ["ask-size-on-chat", "ask-tea-on-chat"] {
        let d = read(name);
        let p = d.pages.as_ref().unwrap();
        assert_eq!((d.selected, p.declines), (Some(3), Some(3)), "{name}");
        assert!(!d.options[3].takes_text, "{name}");
    }
}

#[test]
fn forms_are_offered_with_the_records_questions() {
    let three = record(&[&LAYERS, &AGENT, &CHECKS]);
    for name in ["ask-layers", "ask-layers-on-next", "ask-agent", "ask-agent-again", "ask-checks", "ask-review"] {
        assert_eq!(pages::offer(&read(name), &three), Ok(()), "{name}");
    }
    assert_eq!(pages::offer(&read("ask-tools"), &record(&[&TOOLS])), Ok(()));
    assert_eq!(pages::offer(&read("ask-fruit"), &record(&[&FRUIT])), Ok(()));
    assert_eq!(pages::offer(&read("ask-review-unanswered"), &record(&[&COLOUR, &SIZE])), Ok(()));
    // Other questions, a question of another kind, a renamed option.
    assert_eq!(pages::offer(&read("ask-layers"), &record(&[&LAYERS, &AGENT])), Err("question_not_in_record"));
    assert_eq!(pages::offer(&read("ask-layers"), &[]), Err("question_not_in_record"));
    let mut single = three.clone();
    single[0].multi_select = Some(false);
    assert_eq!(pages::offer(&read("ask-layers"), &single), Err("question_not_in_record"));
    let mut renamed = three.clone();
    renamed[1].options[1].label = "Beta two".into();
    assert_eq!(pages::offer(&read("ask-agent"), &renamed), Err("question_not_in_record"));
    let mut other = three;
    other[2].text = "How is it checked?".into();
    assert_eq!(pages::offer(&read("ask-review"), &other), Err("question_not_in_record"));
}

// ---------------------------------------------------------------------------
// Walks.

/// The captured walk: two options ticked and a two-line text on a
/// several-choices question, typed text on a single-choice one, an option
/// on the last; the record the captures show.
#[test]
fn three_questions_of_every_kind() {
    let qs = [&LAYERS, &AGENT, &CHECKS];
    let answers = [ans(0, &[1, 2], Some("Docs too and notes\nsecond line")), ans(1, &[], Some("Gamma first")), ans(2, &[1], None)];
    let mut walk = answer_walk(&qs, &answers);
    // The first step on the captured screen.
    assert_eq!(walk.clone().next(&claude::read(&real("ask-layers"))), Move::Keys(vec!["down"]));
    let mut f = Form::new(&qs);
    drive(&mut walk, &mut f).unwrap();
    assert_eq!(
        f.keys,
        [
            "down",
            "space",
            "down",
            "space",
            "down",
            "paste \"Docs too and notes\\nsecond line\"",
            "down",
            "enter",
            "down",
            "down",
            "paste \"Gamma first\"",
            "enter",
            "down",
            "enter",
            "enter"
        ]
    );
    assert_eq!(
        f.sent(),
        [
            ("Which layers should change?", "Protocol, Page, Docs too and notes\nsecond line"),
            ("Which agent goes first?", "Gamma first"),
            ("How is it verified?", "By hand")
        ]
    );
}

#[test]
fn one_question_that_takes_several_choices() {
    let qs = [&TOOLS];
    let mut walk = answer_walk(&qs, &[ans(0, &[0, 2], Some("Tape"))]);
    let mut f = Form::new(&qs);
    drive(&mut walk, &mut f).unwrap();
    assert_eq!(f.keys, ["space", "down", "down", "space", "down", "paste \"Tape\"", "down", "enter", "enter"]);
    assert_eq!(f.sent(), [("Which tools do you use?", "Hammer, Glue, Tape")]);
    // Options only.
    let mut walk = answer_walk(&qs, &[ans(0, &[1], None)]);
    let mut f = Form::new(&qs);
    drive(&mut walk, &mut f).unwrap();
    assert_eq!(f.keys, ["down", "space", "down", "down", "down", "enter", "enter"]);
    assert_eq!(f.sent(), [("Which tools do you use?", "Saw")]);
    // Text only.
    let mut walk = answer_walk(&qs, &[ans(0, &[], Some("Pliers"))]);
    let mut f = Form::new(&qs);
    drive(&mut walk, &mut f).unwrap();
    assert_eq!(f.sent(), [("Which tools do you use?", "Pliers")]);
}

/// One single-choice question: Enter on the choice sends it.
#[test]
fn one_question_without_tabs() {
    let qs = [&FRUIT];
    let mut walk = answer_walk(&qs, &[ans(0, &[1], None)]);
    let mut f = Form::new(&qs);
    drive(&mut walk, &mut f).unwrap();
    assert_eq!(f.keys, ["down", "enter"]);
    assert_eq!(f.sent(), [("Which fruit?", "Pear")]);
    let mut walk = answer_walk(&qs, &[ans(0, &[], Some("Mango"))]);
    let mut f = Form::new(&qs);
    drive(&mut walk, &mut f).unwrap();
    assert_eq!(f.keys, ["down", "down", "paste \"Mango\"", "enter"]);
    assert_eq!(f.sent(), [("Which fruit?", "Mango")]);
    // On the captured screen with the text typed: Enter sends.
    let mut walk = answer_walk(&qs, &[ans(0, &[], Some("Mango"))]);
    assert_eq!(walk.next(&claude::read(&real("ask-fruit-typed"))), Move::Submit("enter"));
    // Two lines.
    let qs = [&NOTE];
    let mut walk = answer_walk(&qs, &[ans(0, &[], Some("first line\nsecond line"))]);
    let mut f = Form::new(&qs);
    drive(&mut walk, &mut f).unwrap();
    assert_eq!(f.sent(), [("Any note?", "first line\nsecond line")]);
}

/// Answers given in the terminal first: the walk goes back to the first
/// question (Shift+Tab) and sets each again, replacing a choice and
/// unticking what the answer does not hold.
#[test]
fn answers_given_in_the_terminal_are_set_again() {
    let qs = [&COLOUR, &SIZE];
    let mut f = Form::new(&qs);
    f.choice[0] = Some(0);
    f.show(1);
    let mut walk = answer_walk(&qs, &picks(&[1, 0]));
    drive(&mut walk, &mut f).unwrap();
    assert_eq!(f.keys, ["shift+tab", "down", "enter", "enter", "enter"]);
    assert_eq!(f.sent(), [("Which colour?", "Blue"), ("Which size?", "Small")]);
    // From the review, everything answered otherwise.
    let qs = [&DAY, &FOOD];
    let mut f = Form::new(&qs);
    f.choice[0] = Some(0);
    f.ticks[1] = vec![true, false, true];
    f.show(2);
    let mut walk = answer_walk(&qs, &[ans(0, &[1], None), ans(1, &[1], None)]);
    drive(&mut walk, &mut f).unwrap();
    assert_eq!(f.keys, ["shift+tab", "shift+tab", "down", "enter", "space", "down", "space", "down", "space", "down", "down", "enter", "enter"]);
    assert_eq!(f.sent(), [("Which day?", "Friday"), ("Which foods?", "Beans")]);
    // The captured review with nothing answered: back to the last question,
    // then the first.
    let mut walk = answer_walk(&[&COLOUR, &SIZE], &picks(&[0, 0]));
    assert_eq!(walk.next(&claude::read(&real("ask-review-unanswered"))), Move::Keys(vec!["shift+tab"]));
}

#[test]
fn chat_about_this_ends_the_form() {
    let two = [&COLOUR, &SIZE];
    let mut f = Form::new(&two);
    let mut walk = FormWalk::decline(&record(&two));
    drive(&mut walk, &mut f).unwrap();
    assert_eq!((f.keys.as_slice(), f.end.clone()), (&["down".to_owned(), "down".into(), "down".into(), "enter".into()][..], Some(End::Declined)));
    // From a several-choices question: past "Next".
    let three = [&LAYERS, &AGENT, &CHECKS];
    let mut f = Form::new(&three);
    let mut walk = FormWalk::decline(&record(&three));
    drive(&mut walk, &mut f).unwrap();
    assert_eq!(f.keys.len(), 6);
    assert_eq!(f.end, Some(End::Declined));
    // From the review: back to the last question first.
    let mut f = Form::new(&two);
    f.show(2);
    let mut walk = FormWalk::decline(&record(&two));
    drive(&mut walk, &mut f).unwrap();
    assert_eq!(f.keys, ["shift+tab", "down", "down", "down", "enter"]);
    // The captured cursor on it: Enter.
    let mut walk = FormWalk::decline(&record(&two));
    assert_eq!(walk.next(&claude::read(&real("ask-size-on-chat"))), Move::Submit("enter"));
    let mut walk = FormWalk::decline(&record(&[&TEA]));
    assert_eq!(walk.next(&claude::read(&real("ask-tea-on-chat"))), Move::Submit("enter"));
}

/// Refused before any key: answers that do not fit the questions, text
/// where the form takes none.
#[test]
fn answers_that_do_not_fit_are_refused_before_any_key() {
    let qs = record(&[&LAYERS, &AGENT, &CHECKS]);
    let ok = [ans(0, &[0], None), ans(1, &[0], None), ans(2, &[0], None)];
    assert!(FormWalk::answer(&qs, &ok, true).is_ok());
    let err = |a: &[AnswerItem], types: bool| FormWalk::answer(&qs, a, types).unwrap_err().0;
    // Typed text where the form takes none, or the question allows none.
    let typed = [ans(0, &[0], None), ans(1, &[], Some("Gamma")), ans(2, &[0], None)];
    assert_eq!(err(&typed, false), NotSentReason::TextUnsupported);
    let mut no_text = qs.clone();
    no_text[1].allows_text = Some(false);
    assert_eq!(FormWalk::answer(&no_text, &typed, true).unwrap_err().0, NotSentReason::TextUnsupported);
    // A single-choice question with an option and text, or two options.
    assert_eq!(err(&[ans(0, &[0], None), ans(1, &[0], Some("Gamma")), ans(2, &[0], None)], true), NotSentReason::OptionGone);
    assert_eq!(err(&[ans(0, &[0], None), ans(1, &[0, 1], None), ans(2, &[0], None)], true), NotSentReason::OptionGone);
    // A question without an answer, answered twice, unknown; an option of
    // another question; a several-choices question with nothing.
    assert_eq!(err(&ok[..2], true), NotSentReason::OptionGone);
    assert_eq!(err(&[ok[0].clone(), ok[1].clone(), ok[2].clone(), ok[0].clone()], true), NotSentReason::OptionGone);
    assert_eq!(err(&[ok[0].clone(), ok[1].clone(), ans(3, &[0], None)], true), NotSentReason::OptionGone);
    let mut foreign = ok.clone();
    foreign[0].option_ids = vec![OptionId::from("q1o0")];
    assert_eq!(err(&foreign, true), NotSentReason::OptionGone);
    assert_eq!(err(&[ans(0, &[], None), ok[1].clone(), ok[2].clone()], true), NotSentReason::OptionGone);
    // Blank text is no answer.
    assert_eq!(err(&[ans(0, &[], Some("  ")), ok[1].clone(), ok[2].clone()], true), NotSentReason::OptionGone);
}

/// A screen that is not what the walk expects stops it: nothing more is
/// pressed, the user finishes in the terminal. Enter is never pressed on an
/// empty write-in row (it would cancel the form).
#[test]
fn a_screen_the_walk_does_not_expect_stops_it() {
    let two = [&COLOUR, &SIZE];
    // Enter does not move on: one Enter, then the walk gives up.
    let mut f = Form::new(&two);
    f.stuck = true;
    let mut walk = answer_walk(&two, &picks(&[0, 0]));
    assert_eq!(drive(&mut walk, &mut f).unwrap_err().0, NotSentReason::AnswerInTerminal);
    assert_eq!(f.keys, ["enter"]);
    // The paste does not land: no Enter on the empty row.
    let mut f = Form::new(&two);
    f.deaf = true;
    let mut walk = answer_walk(&two, &[ans(0, &[], Some("Green")), ans(1, &[0], None)]);
    assert_eq!(drive(&mut walk, &mut f).unwrap_err().0, NotSentReason::AnswerInTerminal);
    assert_eq!(f.keys, ["down", "down", "paste \"Green\""]);
    assert!(f.end.is_none());
    // The write-in row holds other text typed in the terminal.
    let mut f = Form::new(&two);
    f.text[0] = "Teal".into();
    let mut walk = answer_walk(&two, &[ans(0, &[], Some("Green")), ans(1, &[0], None)]);
    assert!(matches!(drive(&mut walk, &mut f), Err((NotSentReason::AnswerInTerminal, _))));
    assert!(f.keys.is_empty());
    // Text typed in the terminal on a several-choices question whose answer
    // has none: it would be sent too.
    let mut f = Form::new(&[&TOOLS]);
    f.text[0] = "Tape".into();
    let mut walk = answer_walk(&[&TOOLS], &[ans(0, &[0], None)]);
    assert!(matches!(drive(&mut walk, &mut f), Err((NotSentReason::AnswerInTerminal, _))));
    // The review lists another answer than the one chosen: no Submit.
    let mut f = Form::new(&[&TOOLS]);
    let mut walk = answer_walk(&[&TOOLS], &[ans(0, &[0], None)]);
    while !f.on_review() {
        match walk.next(&f.state()) {
            Move::Keys(keys) => keys.into_iter().for_each(|k| f.press(k)),
            other => panic!("{other:?}"),
        }
    }
    f.ticks[0][1] = true;
    assert!(matches!(walk.next(&f.state()), Move::Stop(NotSentReason::AnswerInTerminal, _)));
    // Another form than the request's questions.
    let mut walk = answer_walk(&two, &picks(&[0, 0]));
    assert!(matches!(walk.next(&claude::read(&real("ask-layers"))), Move::Stop(NotSentReason::AnswerInTerminal, _)));
    // The arrows do not land: the walk waits, then the selection is not
    // confirmed.
    let mut walk = answer_walk(&two, &picks(&[1, 0]));
    let start = Form::new(&two).state();
    assert_eq!(walk.next(&start), Move::Keys(vec!["down"]));
    assert_eq!(walk.next(&start), Move::Again);
    assert_eq!(walk.stalled().0, NotSentReason::SelectionNotConfirmed);
    // The form went away (answered or cancelled in the terminal).
    assert!(matches!(walk.next(&ScreenState::Unknown { why: "working" }), Move::Stop(NotSentReason::RequestGone, _)));
}

/// Typed text is checked as a prompt is before any key, its line breaks
/// made LF (a bracketed paste keeps them; the record holds "\n").
#[test]
fn typed_text_is_prepared_before_any_key() {
    use yahui_agents::screen::answer_text;
    use yahui_protocol::agent::{TextRefusal, PROMPT_MAX_BYTES};
    assert_eq!(answer_text("one\r\ntwo\rthree"), Ok("one\ntwo\nthree".to_owned()));
    assert_eq!(answer_text("tab\there"), Ok("tab\there".to_owned()));
    assert_eq!(answer_text(" \n "), Err(TextRefusal::EmptyText));
    assert_eq!(answer_text("red\u{1b}[31m"), Err(TextRefusal::ControlCharacters));
    assert_eq!(answer_text(&"x".repeat(PROMPT_MAX_BYTES + 1)), Err(TextRefusal::TextTooLarge));
}
