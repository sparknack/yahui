//! Question forms answered from Yahui in one action: every question of a
//! dialog at once, with several choices where a question takes them and
//! typed text where it allows it (`Request.answer_by: questions`,
//! docs/03-agents/03.03-message-representation.md §6, §9).
//!
//! Claude Code's AskUserQuestion is one (observed on 2.1.332; captures in
//! `tests/fixtures/screens/claude/ask-*`):
//!
//! - one single-choice question has no tabs (" ☐ Fruit"); Enter on a
//!   choice answers at once;
//! - several questions, or one that takes several choices, have a header
//!   of tabs ("←  ☐ Layers  ☐ Agent  ✔ Submit  →", ☒ once a question has
//!   an answer; the tab shown is drawn on a background colour) and a last
//!   tab that reviews the answers: "Review your answers", each question
//!   ("● …") with its answer ("→ …", choices joined with ", "), "⚠ Some
//!   questions are unanswered" when one has none, then "1. Submit answers"
//!   and "2. Cancel"; that tab has no key hint row. Tab / Shift+Tab (and
//!   ←/→ off a text row) go between the tabs;
//! - a single-choice tab: ↑/↓ move the cursor, Enter chooses and shows the
//!   next tab (the review after the last); a tab shown again has its
//!   choice marked "Label ✔", and Enter on another choice replaces it;
//! - a several-choices tab: options "[ ] Label", Space (or Enter) ticks the
//!   one under the cursor ("[✔]"); a row "Next" (before more questions) or
//!   "Submit" (the last) below the options moves on;
//! - every page has a write-in row after the question's options ("Type
//!   something." faint; "[ ] Type something" on a several-choices page):
//!   with the cursor on it, what is typed or pasted goes into it (a
//!   bracketed paste keeps its line breaks), and on a several-choices page
//!   text ticks it (deleting it unticks it); Enter on it with text chooses
//!   the text, and Enter on it **empty cancels the whole form** (the turn
//!   stops), so it is never pressed empty;
//! - "Chat about this", after a rule, ends the form without the answers:
//!   the agent is told the user wants to clarify, and asks.
//!
//! From 2.1.341 (observed on 2.1.346; captures in
//! `tests/fixtures/screens/claude/ask346-*`) the same keys do the same
//! things, with these differences:
//!
//! - one question has no tabs and no review even when it takes several
//!   choices: Enter on its "Submit" row sends it; several questions have
//!   tabs ("Ask  Day ✔   Food   Submit"), ←/→ go between them as Tab /
//!   Shift+Tab do;
//! - the review (the "Submit" tab) lists every question by its tab name,
//!   "Not answered" for one without an answer, above "Submit answers" and
//!   "Cancel", with a key hint row;
//! - the write-in row reads "Type something else" and is the last option;
//!   Enter on it empty does nothing; text left in it goes with a single
//!   choice chosen by Enter on another option, as a note
//!   (`toolUseResult.annotations`), so the walk never chooses an option
//!   while it holds text the answer does not have;
//! - there is no "Chat about this": [`Pages::declines`] is `None`.
//!
//! The record (`toolUseResult.answers`) keys each answer by its question:
//! the label, the text, or a several-choices question's labels and text
//! joined with ", ".
//!
//! A [`FormWalk`] answers such a form one screen at a time: each step's
//! keys only when the screen shows what the last step should have made,
//! nothing more pressed at the first screen it does not expect. Before
//! anything is sent the review lists every question with the answer
//! chosen; only then is "Submit answers" pressed (one question without
//! tabs: its Enter is the key that sends).

use super::{arrows, squash, Dialog, DialogKind, Move, ScreenState, Walk};
use serde::Serialize;
use yahui_protocol::agent::{AnswerItem, ItemBody, ItemId, NotSentReason, Question, ToolDisplay, ToolState};

/// What a question form shows of itself.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Pages {
    /// The questions' names as the header shows them, in order (with tabs,
    /// the last tab, the one that submits, is not one of them).
    pub names: Vec<String>,
    /// Which questions show as answered.
    pub answered: Vec<bool>,
    /// The header has tabs and the form a review tab; false: one
    /// single-choice question, answered by Enter on its choice.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub tabs: bool,
    /// The review tab is shown, not a question.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub on_review: bool,
    /// The review tab's rows: each answered question and its answer as
    /// shown.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub review: Vec<ReviewRow>,
    /// The review tab says some questions have no answer.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub unanswered: bool,
    /// The review tab's option that sends the answers (index into the
    /// dialog's `options`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub submit: Option<usize>,
    /// A question that takes several choices: each option's tick as shown
    /// (the write-in row's too), in the order of the dialog's `options`
    /// (empty for a single-choice question).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ticks: Vec<bool>,
    /// The row under a several-choices question's options that moves on
    /// ("Next", "Submit"); `Dialog.on_submit` when the cursor is on it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_row: Option<String>,
    /// The write-in row (index into the dialog's `options`): typed text
    /// goes into it while the cursor is on it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub write_in: Option<usize>,
    /// The write-in row shows its placeholder, not text.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub write_in_empty: bool,
    /// The option that ends the form without the answers ("Chat about
    /// this"; index into the dialog's `options`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub declines: Option<usize>,
    /// Yahui types an answer's text into the write-in rows (the reader
    /// knows the form takes a paste there; the source clears it where the
    /// terminal's runtime cannot paste).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub types_text: bool,
}

/// One question and its answer as a review tab lists them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReviewRow {
    /// The question as the review names it: its text (Claude Code 2.1.332)
    /// or its name (Claude Code 2.1.341 on, opencode).
    pub question: String,
    pub answer: String,
}

/// An open question call of the current turn: a running call that asks
/// questions and has no answers recorded (a result, or the cancel that
/// fails it, closes it).
#[derive(Debug, Clone, PartialEq)]
pub struct OpenCall {
    /// The call's item in the record.
    pub item: ItemId,
    /// The agent's tool call id.
    pub call_id: String,
    /// Its questions, as the record gives them (their ids are the
    /// request's).
    pub questions: Vec<Question>,
}

/// The open question calls of the record's current turn, in order: every
/// item of the turn is looked at, however many records follow the call.
pub fn open_calls(p: &crate::Projection) -> Vec<OpenCall> {
    let Some(turn) = p.current_turn_id() else { return Vec::new() };
    p.turn_item_ids(turn)
        .iter()
        .filter_map(|id| {
            let it = p.item(id)?;
            let ItemBody::ToolCall(t) = &it.body else { return None };
            if !matches!(t.state, ToolState::Running | ToolState::Preparing) {
                return None;
            }
            match &t.display {
                Some(ToolDisplay::Question { questions, answers }) if answers.is_empty() && !questions.is_empty() => {
                    Some(OpenCall { item: it.id.clone(), call_id: t.call_id.clone(), questions: questions.clone() })
                }
                _ => None,
            }
        })
        .collect()
}

/// The questions of the question call the agent waits on now: the latest
/// open call of the current turn ([`open_calls`]).
pub fn asked_questions(p: &crate::Projection) -> Option<Vec<Question>> {
    open_calls(p).pop().map(|c| c.questions)
}

/// The open call the form `d` asks: the one call of the current turn
/// whose questions the form shows ([`offer`]). Several that fit equally
/// (the same names, options and kinds, texts the screen cannot tell
/// apart), or none: `question_not_in_record`, answered in the terminal.
/// Where several fit, one whose every text read matches exactly is taken
/// over ones that only fit a wrapped or truncated text.
pub fn matched_call(d: &Dialog, p: &crate::Projection) -> Result<OpenCall, &'static str> {
    let mut fits: Vec<(OpenCall, bool)> = Vec::new();
    for c in open_calls(p) {
        if let Ok((_, exact)) = locate(d, &pages_of_questions(&c.questions)) {
            fits.push((c, exact));
        }
    }
    if fits.len() > 1 {
        fits.retain(|(_, exact)| *exact);
    }
    let [(c, _)] = <[_; 1]>::try_from(fits).map_err(|_| "question_not_in_record")?;
    offer(d, &c.questions)?;
    Ok(c)
}

/// Whether `d` is a question form Yahui answers with every question at
/// once ([`offer`], [`FormWalk`]), on a question or on its review tab.
pub fn answered_together(d: &Dialog) -> bool {
    d.kind == DialogKind::Question && d.pages.is_some()
}

/// Whether Yahui answers the form `d` with one answer per question of
/// `questions` (the record's, in order): `Ok`, or the reason it is
/// answered in the terminal (an `answer_in_terminal` code). The form may
/// show any of its questions or its review, with answers given in the
/// terminal: the walk goes back to the first question and sets each.
///
/// The form is matched by its structure: the tab names (the record's
/// headers, in order), and the page shown one question's options in order
/// and its kind (one choice or several), only one such page. The text read
/// supports it ([`text_fits`]): a wrap, a layout border or a truncation
/// does not stop it; a text that says something else does.
pub fn offer(d: &Dialog, questions: &[Question]) -> Result<(), &'static str> {
    if d.pages.is_none() {
        return Err("unknown_dialog");
    }
    locate(d, &pages_of_questions(questions))?;
    if d.selected.is_none() && !d.on_submit {
        return Err("selection_unreadable");
    }
    Ok(())
}

fn labels(q: &Question) -> Vec<String> {
    q.options.iter().map(|o| o.label.clone()).collect()
}

fn pages_of_questions(questions: &[Question]) -> Vec<Page> {
    questions
        .iter()
        .map(|q| Page {
            name: q.header.clone().unwrap_or_default(),
            text: q.text.clone(),
            labels: labels(q),
            multi: q.multi_select == Some(true),
            choices: Vec::new(),
            typed: None,
        })
        .collect()
}

/// Where the form `d` is among `pages` (the questions it should ask):
/// one of them, or its review; and whether every text read matched
/// exactly. `question_not_in_record` when it is not these questions, or
/// the page shown fits more than one of them.
fn locate(d: &Dialog, pages: &[Page]) -> Result<(Where, bool), &'static str> {
    const NO: &str = "question_not_in_record";
    let p = d.pages.as_ref().filter(|_| d.kind == DialogKind::Question).ok_or(NO)?;
    if !same_pages(p, pages) {
        return Err(NO);
    }
    if p.on_review {
        // Each row a question of the record's, in order.
        let mut exact = true;
        let mut qs = pages.iter();
        let listed = p.review.iter().all(|r| {
            qs.any(|pg| match review_fits(r, pg) {
                Fit::Same => true,
                Fit::Near => {
                    exact = false;
                    true
                }
                Fit::Conflict => false,
            })
        });
        if !listed || p.submit.is_none() {
            return Err(NO);
        }
        return Ok((Where::Review, exact));
    }
    // The pages whose options and kind the page shows, the text not saying
    // otherwise; of several, the one the text names exactly.
    let shown = d.question.as_deref().unwrap_or("");
    let fits: Vec<(usize, Fit)> = pages
        .iter()
        .enumerate()
        .filter(|(_, pg)| same_options(d, &pg.labels) && pg.multi == !p.ticks.is_empty())
        .map(|(k, pg)| (k, text_fits(shown, &pg.text)))
        .filter(|(_, f)| *f != Fit::Conflict)
        .collect();
    let same: Vec<usize> = fits.iter().filter(|(_, f)| *f == Fit::Same).map(|(k, _)| *k).collect();
    match (fits.as_slice(), same.as_slice()) {
        ([(k, f)], _) => Ok((Where::Page(*k), *f == Fit::Same)),
        (_, [k]) => Ok((Where::Page(*k), true)),
        _ => Err(NO),
    }
}

/// The header names the record's questions (their short labels), in order.
fn same_pages(p: &Pages, pages: &[Page]) -> bool {
    p.names.len() == pages.len()
        && p.answered.len() == pages.len()
        && (p.tabs || pages.len() == 1)
        && p.names.iter().zip(pages).all(|(n, pg)| !pg.name.is_empty() && text_fits(n, &pg.name) != Fit::Conflict)
}

/// The page's first options are the question's, in order (the form's own
/// rows follow them: Claude Code's write-in row and "Chat about this").
fn same_options(d: &Dialog, labels: &[String]) -> bool {
    d.options.len() >= labels.len() && d.options.iter().zip(labels).all(|(o, l)| squash(&o.label) == squash(l))
}

/// How a text read from the screen fits the record's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fit {
    /// The same words (white space aside).
    Same,
    /// The same but for what the screen does to a text: a word broken by
    /// a wrap, a layout border left in or a `|` taken for one, the end cut
    /// off ("…"), or nothing read.
    Near,
    /// Another text.
    Conflict,
}

fn text_fits(shown: &str, record: &str) -> Fit {
    if squash(shown) == squash(record) {
        return Fit::Same;
    }
    let lines = |s: &str| -> String { s.chars().filter(|c| !c.is_whitespace() && !matches!(c, '│' | '|')).collect() };
    let (a, b) = (lines(shown), lines(record));
    if a.is_empty() || a == b {
        return Fit::Near;
    }
    let cut = a.strip_suffix('…').or_else(|| a.strip_suffix("...")).filter(|c| !c.is_empty());
    if cut.is_some_and(|c| b.starts_with(c)) {
        return Fit::Near;
    }
    Fit::Conflict
}

/// How a review row's question fits a page: by the question's text
/// (2.1.332 lists the questions), or by its name (2.1.341 lists the tabs).
fn review_fits(r: &ReviewRow, pg: &Page) -> Fit {
    match text_fits(&r.question, &pg.text) {
        Fit::Conflict if !pg.name.is_empty() => text_fits(&r.question, &pg.name),
        f => f,
    }
}

/// White space taken out: a typed text and the rows that show it compare
/// equal however the dialog wraps it or joins its lines.
fn bare(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect()
}

/// The text the write-in row of `d` shows (its rows joined), when it holds
/// text.
fn write_in_text(d: &Dialog) -> Option<String> {
    let p = d.pages.as_ref()?;
    let w = p.write_in?;
    if p.write_in_empty {
        return None;
    }
    let o = d.options.get(w)?;
    Some(match &o.description {
        Some(more) => format!("{} {more}", o.label),
        None => o.label.clone(),
    })
}

/// One question of a walk: what the record says the page shows, and the
/// answer chosen for it.
#[derive(Debug, Clone)]
struct Page {
    name: String,
    text: String,
    labels: Vec<String>,
    multi: bool,
    /// The options chosen (indexes, ascending).
    choices: Vec<usize>,
    /// The typed answer (prepared by the source: line breaks as LF).
    typed: Option<String>,
}

impl Page {
    /// The answer as the review lists it, in pieces: the labels chosen and
    /// the text, white space taken out.
    fn pieces(&self) -> Vec<String> {
        let mut v: Vec<String> = self.choices.iter().map(|c| self.labels[*c].clone()).collect();
        v.extend(self.typed.clone());
        let mut v: Vec<String> = v.join(", ").split(',').map(bare).collect();
        v.sort();
        v
    }
}

/// A place in the form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Where {
    Page(usize),
    Review,
}

/// A cursor position on a question page, in the order ↑/↓ go: the options
/// (write-in row included), the "Next" / "Submit" row of a several-choices
/// question, then "Chat about this".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pos {
    Opt(usize),
    NextRow,
}

/// What the last step should have made the screen show.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Expect {
    /// Arrows: the cursor at `at` on the same place.
    Cursor { at: Where, to: Pos },
    /// Space: option `i` of page `page` ticked (`on`) or not.
    Tick { page: usize, i: usize, on: bool },
    /// A paste: page `page`'s write-in row shows the text.
    Typed { page: usize },
    /// Enter or Shift+Tab: the form shows this place.
    Show(Where),
}

/// What the walk was asked to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Goal {
    /// Answer every question and send the answers.
    Answer,
    /// Press the option that ends the form without the answers ("Chat
    /// about this").
    Decline,
}

/// Answering a question form: one screen at a time, the keys for the next
/// step only when the screen shows what the last step should have made
/// ([`Walk`]).
#[derive(Debug, Clone)]
pub struct FormWalk {
    pages: Vec<Page>,
    goal: Goal,
    /// The first question the walk has not set yet.
    next_page: usize,
    expect: Option<Expect>,
    /// The dialog as it was before the last step: the same dialog read
    /// again means not redrawn yet.
    before: Option<Dialog>,
    /// The kind of the last step, for [`Walk::stalled`].
    last: Last,
    done: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Last {
    Nothing,
    Arrows,
    Tick,
    Typed,
    Enter,
    Back,
}

impl FormWalk {
    /// The walk that answers `questions` (the record's, as the request
    /// gives them) with `answers`: one per question, in any order; a
    /// single-choice question takes one option or text, a several-choices
    /// one any of its options and text, at least one. Text must have been
    /// prepared ([`super::answer_text`]); `types_text`: the form takes it
    /// ([`Pages::types_text`]). Refused before any key: an answer that does
    /// not fit (`option_gone`), text where the form takes none
    /// (`text_unsupported`).
    pub fn answer(questions: &[Question], answers: &[AnswerItem], types_text: bool) -> Result<FormWalk, (NotSentReason, &'static str)> {
        if answers.len() != questions.len() || answers.iter().any(|a| !questions.iter().any(|q| q.id == a.question_id)) {
            return Err((NotSentReason::OptionGone, "the answers are not one for each question"));
        }
        let mut pages = Vec::new();
        for q in questions {
            let mine: Vec<&AnswerItem> = answers.iter().filter(|a| a.question_id == q.id).collect();
            let [a] = mine.as_slice() else {
                return Err((NotSentReason::OptionGone, "the answers are not one for each question"));
            };
            let mut choices = Vec::new();
            for o in &a.option_ids {
                let Some(i) = q.options.iter().position(|x| &x.id == o) else {
                    return Err((NotSentReason::OptionGone, "no such option on the question"));
                };
                if !choices.contains(&i) {
                    choices.push(i);
                }
            }
            choices.sort_unstable();
            let typed = a.text.clone().filter(|t| !t.trim().is_empty());
            if typed.is_some() && (!types_text || q.allows_text == Some(false)) {
                return Err((NotSentReason::TextUnsupported, "this question's typed answer is given in the terminal"));
            }
            let multi = q.multi_select == Some(true);
            let fits = if multi { !choices.is_empty() || typed.is_some() } else { choices.len() + usize::from(typed.is_some()) == 1 };
            if !fits {
                return Err((NotSentReason::OptionGone, if multi { "a question needs a choice" } else { "a question takes one of its options or text" }));
            }
            pages.push(Page { name: q.header.clone().unwrap_or_default(), text: q.text.clone(), labels: labels(q), multi, choices, typed });
        }
        if pages.is_empty() {
            return Err((NotSentReason::OptionGone, "no questions"));
        }
        Ok(FormWalk::new(pages, Goal::Answer))
    }

    /// The walk that presses the form's option that ends it without the
    /// answers ("Chat about this") on the question shown.
    pub fn decline(questions: &[Question]) -> FormWalk {
        let pages = questions
            .iter()
            .map(|q| Page {
                name: q.header.clone().unwrap_or_default(),
                text: q.text.clone(),
                labels: labels(q),
                multi: q.multi_select == Some(true),
                choices: Vec::new(),
                typed: None,
            })
            .collect();
        FormWalk::new(pages, Goal::Decline)
    }

    fn new(pages: Vec<Page>, goal: Goal) -> FormWalk {
        FormWalk { pages, goal, next_page: 0, expect: None, before: None, last: Last::Nothing, done: false }
    }

    /// Where the form `d` is: one of the walk's questions (by its
    /// structure, as [`offer`] matches it, with the write-in row) or its
    /// review.
    fn where_is(&self, d: &Dialog) -> Option<Where> {
        let (w, _) = locate(d, &self.pages).ok()?;
        let p = d.pages.as_ref()?;
        match w {
            Where::Review => p.submit.filter(|i| *i < d.options.len()).map(|_| Where::Review),
            Where::Page(k) => p.write_in.is_some().then_some(Where::Page(k)),
        }
    }

    /// The cursor's position as an index in ↑/↓ order.
    fn cursor(&self, d: &Dialog) -> Option<usize> {
        let p = d.pages.as_ref()?;
        if d.on_submit {
            return p.write_in.map(|w| w + 1);
        }
        let s = d.selected?;
        Some(match (p.next_row.is_some(), p.write_in) {
            (true, Some(w)) if s > w => s + 1,
            _ => s,
        })
    }

    fn index(d: &Dialog, at: Pos) -> Option<usize> {
        let p = d.pages.as_ref()?;
        Some(match at {
            Pos::Opt(i) => match (p.next_row.is_some(), p.write_in) {
                (true, Some(w)) if i > w => i + 1,
                _ => i,
            },
            Pos::NextRow => p.write_in? + 1,
        })
    }

    /// The cursor is at `at`.
    fn at(&self, d: &Dialog, at: Pos) -> bool {
        match at {
            Pos::NextRow => d.on_submit,
            Pos::Opt(i) => !d.on_submit && d.selected == Some(i),
        }
    }

    /// Whether the screen shows what the last step should have made.
    fn met(&self, d: &Dialog, e: &Expect) -> bool {
        match e {
            Expect::Cursor { at, to } => self.where_is(d) == Some(*at) && self.at(d, *to),
            Expect::Tick { page, i, on } => {
                self.where_is(d) == Some(Where::Page(*page)) && d.pages.as_ref().is_some_and(|p| p.ticks.get(*i) == Some(on))
            }
            Expect::Typed { page } => {
                let want = self.pages[*page].typed.as_deref().map(bare);
                self.where_is(d) == Some(Where::Page(*page)) && write_in_text(d).map(|t| bare(&t)) == want
            }
            Expect::Show(w) => self.where_is(d) == Some(*w),
        }
    }

    /// A step: the keys, what they should make the screen show.
    fn step(&mut self, d: &Dialog, keys: Vec<&'static str>, e: Expect, last: Last) -> Move {
        self.before = Some(d.clone());
        self.expect = Some(e);
        self.last = last;
        Move::Keys(keys)
    }

    /// The arrows from the cursor to `to` on the page or review shown.
    fn move_to(&mut self, d: &Dialog, here: Where, to: Pos) -> Move {
        let (Some(from), Some(dest)) = (self.cursor(d), Self::index(d, to)) else {
            return Move::Stop(NotSentReason::SelectionNotConfirmed, "the selection is not readable");
        };
        self.step(d, arrows(from, dest), Expect::Cursor { at: here, to }, Last::Arrows)
    }

    /// Enter on the page's choice or its "Next" row: the next question or
    /// the review (with tabs), or the key that sends (one question without
    /// tabs).
    fn enter(&mut self, d: &Dialog, k: usize) -> Move {
        if !d.pages.as_ref().is_some_and(|p| p.tabs) {
            self.done = true;
            self.before = Some(d.clone());
            return Move::Submit("enter");
        }
        self.next_page = k + 1;
        let next = if k + 1 < self.pages.len() { Where::Page(k + 1) } else { Where::Review };
        self.step(d, vec!["enter"], Expect::Show(next), Last::Enter)
    }

    /// The next step on question page `k`, which the walk sets now.
    fn on_page(&mut self, d: &Dialog, k: usize) -> Move {
        let p = d.pages.as_ref().expect("where_is checked the pages").clone();
        let w = p.write_in.expect("where_is checked the write-in row");
        let pg = self.pages[k].clone();
        let shown = write_in_text(d);
        // Text in the write-in row the answer does not have stops the walk
        // before any key on the page: typed in the terminal where the
        // answer has none, it would be sent too (a several-choices
        // question's text is one more choice; 2.1.346 sends a single choice
        // with it as a note).
        match (&pg.typed, &shown) {
            (Some(t), Some(s)) if bare(s) != bare(t) => {
                return Move::Stop(NotSentReason::AnswerInTerminal, "the question's write-in row already holds other text; finish in the terminal")
            }
            (None, Some(_)) => {
                return Move::Stop(NotSentReason::AnswerInTerminal, "the question's write-in row holds text typed in the terminal; finish in the terminal")
            }
            _ => {}
        }
        if pg.multi {
            // Tick what is chosen, untick what is not (the write-in row is
            // ticked by its text, never by a key).
            for i in 0..pg.labels.len() {
                let want = pg.choices.contains(&i);
                if p.ticks.get(i).copied() != Some(want) {
                    if !self.at(d, Pos::Opt(i)) {
                        return self.move_to(d, Where::Page(k), Pos::Opt(i));
                    }
                    return self.step(d, vec!["space"], Expect::Tick { page: k, i, on: want }, Last::Tick);
                }
            }
        }
        if let (Some(t), None) = (&pg.typed, &shown) {
            if !self.at(d, Pos::Opt(w)) {
                return self.move_to(d, Where::Page(k), Pos::Opt(w));
            }
            self.before = Some(d.clone());
            self.expect = Some(Expect::Typed { page: k });
            self.last = Last::Typed;
            return Move::Type(t.clone());
        }
        // Everything set: Enter on the choice (single), on "Next" /
        // "Submit" (several).
        let on = if pg.multi {
            Pos::NextRow
        } else if pg.typed.is_some() {
            Pos::Opt(w)
        } else {
            Pos::Opt(pg.choices[0])
        };
        if !self.at(d, on) {
            return self.move_to(d, Where::Page(k), on);
        }
        self.enter(d, k)
    }

    /// On the review: every question listed with the answer chosen, then
    /// the cursor to "Submit answers" and the key that sends.
    fn on_review(&mut self, d: &Dialog) -> Move {
        let p = d.pages.as_ref().expect("where_is checked the pages");
        let listed = !p.unanswered
            && p.review.len() == self.pages.len()
            && p.review.iter().zip(&self.pages).all(|(r, pg)| {
                let mut got: Vec<String> = r.answer.split(',').map(bare).collect();
                got.sort();
                review_fits(r, pg) != Fit::Conflict && got == pg.pieces()
            });
        if !listed {
            return Move::Stop(NotSentReason::AnswerInTerminal, "the review does not list the answers chosen; nothing was sent, finish in the terminal");
        }
        let submit = p.submit.expect("where_is checked the submit option");
        if d.selected != Some(submit) {
            let Some(from) = d.selected else {
                return Move::Stop(NotSentReason::SelectionNotConfirmed, "the selection is not readable");
            };
            self.before = Some(d.clone());
            self.expect = Some(Expect::Cursor { at: Where::Review, to: Pos::Opt(submit) });
            self.last = Last::Arrows;
            return Move::Keys(arrows(from, submit));
        }
        self.done = true;
        self.before = Some(d.clone());
        Move::Submit("enter")
    }

    /// Decline: the cursor to the form's option that ends it, then Enter.
    fn decline_on(&mut self, d: &Dialog, here: Where) -> Move {
        let Where::Page(k) = here else {
            // From the review: back to the last question, which has it.
            return self.step(d, vec!["shift+tab"], Expect::Show(Where::Page(self.pages.len() - 1)), Last::Back);
        };
        let Some(i) = d.pages.as_ref().and_then(|p| p.declines) else {
            return Move::Stop(NotSentReason::OptionGone, "the form shows no option that ends it");
        };
        if !self.at(d, Pos::Opt(i)) {
            return self.move_to(d, Where::Page(k), Pos::Opt(i));
        }
        self.done = true;
        self.before = Some(d.clone());
        Move::Submit("enter")
    }
}

impl Walk for FormWalk {
    fn next(&mut self, s: &ScreenState) -> Move {
        let Some(d) = s.dialog() else {
            return Move::Stop(NotSentReason::RequestGone, "the dialog went away");
        };
        if self.done {
            return Move::Stop(NotSentReason::AnswerInTerminal, "the answers were already sent");
        }
        if let Some(e) = self.expect.clone() {
            if !self.met(d, &e) {
                if self.before.as_ref() == Some(d) {
                    return Move::Again;
                }
                return Move::Stop(NotSentReason::AnswerInTerminal, "the form did not show what the last key should have made; nothing was sent, finish in the terminal");
            }
            self.expect = None;
        }
        let Some(here) = self.where_is(d) else {
            return Move::Stop(NotSentReason::AnswerInTerminal, "the form is not the request's questions; answer in the terminal");
        };
        if self.goal == Goal::Decline {
            return self.decline_on(d, here);
        }
        match here {
            // A question after the first one not set yet, or the review
            // before every question is set (answers given in the
            // terminal): back one question.
            Where::Page(k) if k > self.next_page => self.step(d, vec!["shift+tab"], Expect::Show(Where::Page(k - 1)), Last::Back),
            Where::Review if self.next_page < self.pages.len() => {
                self.step(d, vec!["shift+tab"], Expect::Show(Where::Page(self.pages.len() - 1)), Last::Back)
            }
            Where::Page(k) if k == self.next_page => self.on_page(d, k),
            Where::Page(_) => Move::Stop(NotSentReason::AnswerInTerminal, "the form went back to a question already set; finish in the terminal"),
            Where::Review => self.on_review(d),
        }
    }

    fn stalled(&self) -> (NotSentReason, &'static str) {
        match self.last {
            Last::Nothing | Last::Arrows | Last::Tick if self.next_page == 0 && !self.typed_any() => {
                (NotSentReason::SelectionNotConfirmed, "the selection did not land on the option")
            }
            Last::Nothing | Last::Arrows | Last::Tick => {
                (NotSentReason::SelectionNotConfirmed, "the selection did not land on the option; earlier answers are chosen but not sent: finish in the terminal")
            }
            Last::Typed => (NotSentReason::AnswerInTerminal, "the typed text did not show in the question; nothing was sent, finish in the terminal"),
            Last::Enter | Last::Back => (NotSentReason::AnswerInTerminal, "the form did not move on to the next question; finish in the terminal"),
        }
    }
}

impl FormWalk {
    fn typed_any(&self) -> bool {
        self.pages[..self.next_page.min(self.pages.len())].iter().any(|p| p.typed.is_some())
    }
}
