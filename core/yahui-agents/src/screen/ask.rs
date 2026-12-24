//! Question forms of agy, Codex, opencode and omp answered from Yahui in
//! one action: every question at once, several choices where a question
//! takes them, typed text where it allows it (`Request.answer_by:
//! questions`, docs/03-agents/03.03-message-representation.md §9). Claude
//! Code's forms are [`super::pages`].
//!
//! Each agent's reader describes what its screen shows of the form in the
//! same terms ([`Form`]): the question shown (or the review), each option's
//! mark, the text a write-in row holds, an open text entry, whether Enter
//! sends every answer now. The agent's module plans the keys for one
//! question at a time from what the screen shows when the walk gets there
//! (`plan` in `agy.rs`, `codex.rs`, `opencode.rs`, `pi.rs`); an [`AskWalk`]
//! does them one step at a time ([`Walk`]): each step only when the screen
//! shows what the last one should have made, nothing more at the first
//! screen it does not expect. Only the last key sends the answers. Before
//! it the walk has seen every question take its answer; opencode's review
//! and omp's form (all fields on one screen) are checked once more.
//!
//! Typed text goes as a paste of its own (bracketed where the program
//! turned bracketed paste on) into the entry the form opened for it, or the
//! row that takes it; every entry of these four takes one line, so text
//! with a line break or a tab is refused (`text_unsupported`).

use super::{arrows_for, squash, Dialog, Move, ReviewRow, ScreenState, Walk};
use serde::Serialize;
use std::collections::VecDeque;
use yahui_protocol::agent::{AnswerItem, NotSentReason, OptionId, Question, QuestionId, QuestionOption};

/// Whose form it is: which module plans its keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FormAgent {
    Agy,
    Codex,
    Opencode,
    Omp,
}

/// Where a form is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Place {
    /// The question with this index (0-based) is shown; omp shows every
    /// field at once and is always at `Question(0)`.
    Question(usize),
    /// The page that lists every answer before they are sent (opencode's
    /// Submit tab).
    Review,
}

/// One question of a form whose screen shows it whole: a field of omp's
/// form (every question at once), Codex's one question.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Field {
    /// The question: the field's label, or the text above its options.
    pub question: String,
    /// Several choices (checkboxes), not one (radio buttons).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub multi: bool,
    /// The rows of its options (indexes into the dialog's `options`), in
    /// order; a text field's one row (its label, where the cursor rests).
    pub rows: Vec<usize>,
    /// The row that takes typed text as one more choice ("Other: …").
    #[serde(skip_serializing_if = "Option::is_none")]
    pub other: Option<usize>,
    /// A text field: its answer is typed text only.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub text: bool,
    /// Drawn as its summary (omp 19.4.9 and later: a field the cursor is
    /// not in): its options in one row without the "Other" row, so whether
    /// it takes several choices or typed text is not shown.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub summary: bool,
}

/// What a reader sees of a question form, in the same terms for every
/// agent (the dialog's `options` are the rows the cursor goes over).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Form {
    pub agent: FormAgent,
    /// Where the form is; `None`: not readable (opencode's tabs without
    /// colours, a narrow pane's tab line).
    pub place: Option<Place>,
    /// How many questions the form asks.
    pub count: usize,
    /// The question shown takes several choices (its marks are ticks).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub multi: bool,
    /// Each option row's mark: ticked, or chosen (agy's and opencode's ✓,
    /// omp's ◉).
    pub marks: Vec<bool>,
    /// The text each row holds that was typed into it (a write-in row, an
    /// omp text field), not a placeholder.
    pub texts: Vec<Option<String>>,
    /// The row that takes typed text on the question shown (agy's
    /// "Write-in...", Codex's "None of the above", opencode's "Type your own
    /// answer").
    #[serde(skip_serializing_if = "Option::is_none")]
    pub write_in: Option<usize>,
    /// A text entry is open: its text ("" while it shows a placeholder).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entry: Option<String>,
    /// Enter now sends every answer (the last question's, a single
    /// question's, the review's, omp's Submit row).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub sends: bool,
    /// Questions without an answer, as Codex counts them ("(2
    /// unanswered)"; none shown: 0).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unanswered: Option<usize>,
    /// The review's rows: each question's name and answer as shown.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub review: Vec<ReviewRow>,
    /// Every question the form asks, one field each, when the screen shows
    /// them all whole (omp's form; Codex's form of one question with every
    /// option on its own row); empty otherwise.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<Field>,
    /// The screen's `fields` are the questions with no call in the record
    /// (omp: its record holds the form only as markup until it is
    /// answered). Otherwise they stand only for an `origin` call.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub screen_alone: bool,
    /// The record's call the screen's `fields` are asked for ([`origin`]),
    /// set by [`check`] when the record holds no question for the form:
    /// part of the dialog's identity ([`Dialog::fingerprint`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin: Option<yahui_protocol::agent::ItemId>,
    /// Yahui types an answer's text into the form (the source clears it
    /// where the terminal's runtime cannot paste without submitting).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub types_text: bool,
    /// omp: a radio option is picked with Space, not Enter (19.4.9's form
    /// above the input box submits at Enter on an option).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub space_picks: bool,
}

impl Form {
    /// A form with `rows` option rows, nothing marked or typed.
    pub fn new(agent: FormAgent, place: Option<Place>, count: usize, rows: usize) -> Form {
        Form {
            agent,
            place,
            count,
            multi: false,
            marks: vec![false; rows],
            texts: vec![None; rows],
            write_in: None,
            entry: None,
            sends: false,
            unanswered: None,
            review: Vec::new(),
            fields: Vec::new(),
            screen_alone: false,
            origin: None,
            types_text: true,
            space_picks: false,
        }
    }
}

/// The questions the form `d` asks, as the request gives them: omp's from
/// its screen (`screen_alone`); the others' from the record's running
/// question call ([`super::pages::asked_questions`]), else from the screen
/// (`fields`, the form drawn whole) for the call [`check`] took as their
/// origin while the record still has it open ([`origin`]).
pub fn questions(d: &Dialog, record: Option<&crate::Projection>) -> Option<Vec<Question>> {
    let f = d.form.as_ref()?;
    if f.screen_alone {
        return Some(screen_questions(d, f));
    }
    if let Some(qs) = record.and_then(super::pages::asked_questions) {
        return Some(qs);
    }
    (!f.fields.is_empty() && f.origin.is_some() && f.origin == record.and_then(origin)).then(|| screen_questions(d, f))
}

/// The questions of a form the screen shows with several fields of its
/// own (omp's `Ask · N of M answered`), whether Yahui answers it or not:
/// each field with its own options, the same whichever field is open. A
/// read-only card lists them as they are, not as one question holding
/// every option.
pub fn shown_questions(d: &Dialog) -> Option<Vec<Question>> {
    let f = d.form.as_ref().filter(|f| f.screen_alone && f.fields.len() > 1)?;
    Some(screen_questions(d, f))
}

/// The call a question form drawn whole on the screen can be asked for
/// when the record holds no question for it: the one call of the current
/// turn still without its result, when the record shows nothing of what it
/// does (kind other, no display). Such a call can run code that calls the
/// agent's question tool, the question then recorded only as that code's
/// text (Codex's code mode: the model's code run by `exec`). No call open,
/// or more than one: none.
pub fn origin(p: &crate::Projection) -> Option<yahui_protocol::agent::ItemId> {
    use yahui_protocol::agent::{ItemBody, ToolKind, ToolState};
    let turn = p.current_turn_id()?;
    let open: Vec<_> = p
        .turn_item_ids(turn)
        .iter()
        .filter_map(|id| {
            let it = p.item(id)?;
            let ItemBody::ToolCall(t) = &it.body else { return None };
            (matches!(t.state, ToolState::Running | ToolState::Preparing) && t.output.is_none()).then_some((it, t))
        })
        .collect();
    match open.as_slice() {
        [(it, t)] if t.kind == ToolKind::Other && t.display.is_none() => Some(it.id.clone()),
        _ => None,
    }
}

/// The screen's fields as questions: ids `q1`…, option ids `q1.o1`…, in
/// order, each option's description as shown.
fn screen_questions(d: &Dialog, f: &Form) -> Vec<Question> {
    f.fields
        .iter()
        .enumerate()
        .map(|(k, fl)| {
            let qid = format!("q{}", k + 1);
            let options = if fl.text {
                Vec::new()
            } else {
                fl.rows
                    .iter()
                    .enumerate()
                    .map(|(j, r)| QuestionOption {
                        id: OptionId::from(format!("{qid}.o{}", j + 1)),
                        label: d.options.get(*r).map(|o| o.label.clone()).unwrap_or_default(),
                        description: d.options.get(*r).and_then(|o| o.description.clone()),
                        preview: None,
                    })
                    .collect()
            };
            Question {
                id: QuestionId::from(qid),
                text: fl.question.clone(),
                header: None,
                options,
                // A summary does not show the field's kind.
                multi_select: (!fl.summary).then_some(fl.multi),
                allows_text: (!fl.summary).then_some(fl.other.is_some() || fl.text),
                secret: None,
                value_type: None,
                // A secret question is drawn as any other (only its typed
                // text is masked): whether this one is cannot be read.
                secret_unknown: Some(true),
                required: None,
            }
        })
        .collect()
}

/// Checks the form `d` against the questions it asks when it is read: the
/// reason Yahui does not answer it ([`offer`]) in `answer_in_terminal`.
/// A form drawn whole whose question the record does not hold takes its
/// questions from the screen for the record's [`origin`] call; their typed
/// answers are possibly secret (`secret_unknown`: a secret question is
/// drawn as any other), and a walk sends one only once the form shows it
/// back as typed. The record can lag the dialog: the next read checks
/// again.
pub fn check(d: &mut Dialog, record: Option<&crate::Projection>) {
    let Some(f) = d.form.as_mut() else { return };
    if d.answer_in_terminal.is_some() {
        return;
    }
    let asked = record.and_then(super::pages::asked_questions).is_some();
    f.origin = if f.screen_alone || f.fields.is_empty() || asked { None } else { record.and_then(origin) };
    let why = match questions(d, record) {
        Some(qs) => offer(d, &qs).err(),
        None => Some("question_not_in_record"),
    };
    d.answer_in_terminal = why;
}

/// Whether Yahui answers the form `d` with one answer per question of
/// `questions`: only at its first question with nothing answered on the
/// count (Codex's) and no text typed into it in the terminal, with the
/// record's question shown. `Err`: the `answer_in_terminal` code.
pub fn offer(d: &Dialog, questions: &[Question]) -> Result<(), &'static str> {
    let Some(f) = &d.form else { return Err("unknown_dialog") };
    if questions.is_empty() || f.count != questions.len() {
        return Err("question_not_in_record");
    }
    if f.place.is_none() || (d.selected.is_none() && !d.on_submit) {
        return Err("selection_unreadable");
    }
    if f.place != Some(Place::Question(0)) || f.unanswered.is_some_and(|u| u != f.count) {
        return Err("multiple_questions");
    }
    // Text typed in the terminal (an entry open, a row holding text):
    // every walk refuses it before any key, so the form stays there.
    if f.entry.is_some() || f.texts.iter().any(Option::is_some) {
        return Err("multiple_questions");
    }
    if !f.screen_alone && !shows(d, f, &questions[0]) {
        return Err("question_not_in_record");
    }
    Ok(())
}

/// `d` shows question `q`: its text, its options first and in order, the
/// form's write-in row right after them, the marks of its kind.
fn shows(d: &Dialog, f: &Form, q: &Question) -> bool {
    d.question.as_deref().map(squash) == Some(squash(&q.text))
        && d.options.len() > q.options.len()
        && d.options.iter().zip(&q.options).all(|(o, x)| squash(&o.label) == squash(&x.label))
        && f.multi == (q.multi_select == Some(true))
        && f.write_in == Some(q.options.len())
}

/// White space taken out: typed text and the rows that show it compare
/// equal however the agent wraps it.
pub(crate) fn bare(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect()
}

/// The answer to one question: the options chosen (indexes into the
/// question's options, ascending) and the typed text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Want {
    pub(crate) choices: Vec<usize>,
    pub(crate) text: Option<String>,
}

/// The answers as [`Want`]s, one per question in the questions' order;
/// refused before any key: an answer that does not fit (`option_gone`), text
/// where the form takes none or that does not fit one line
/// (`text_unsupported`).
pub(crate) fn wants(questions: &[Question], answers: &[AnswerItem], types_text: bool) -> Result<Vec<Want>, (NotSentReason, &'static str)> {
    if answers.len() != questions.len() || answers.iter().any(|a| !questions.iter().any(|q| q.id == a.question_id)) {
        return Err((NotSentReason::OptionGone, "the answers are not one for each question"));
    }
    let mut out = Vec::new();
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
        let text = a.text.clone().filter(|t| !t.trim().is_empty());
        if let Some(t) = &text {
            if !types_text || q.allows_text != Some(true) {
                return Err((NotSentReason::TextUnsupported, "this question's typed answer is given in the terminal"));
            }
            if q.secret == Some(true) {
                return Err((NotSentReason::TextUnsupported, "a secret answer is typed in the terminal"));
            }
            if t.contains(['\n', '\t']) {
                return Err((NotSentReason::TextUnsupported, "the agent's text entry takes one line: no line breaks or tabs"));
            }
        }
        let fits = if q.multi_select == Some(true) { !choices.is_empty() || text.is_some() } else { choices.len() + usize::from(text.is_some()) == 1 };
        if !fits {
            return Err((NotSentReason::OptionGone, "a question takes one of its options or text (several where it allows several)"));
        }
        out.push(Want { choices, text });
    }
    if out.is_empty() {
        return Err((NotSentReason::OptionGone, "no questions"));
    }
    Ok(out)
}

/// One step of a walk: what to press where the form is at `at`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Step {
    /// The cursor onto row `row` (an index into the dialog's options;
    /// `options.len()` is omp's Submit row), with arrows from where the
    /// screen shows it.
    Cursor { at: Place, row: usize },
    /// Press `key`; the screen must then show `then`.
    Key { at: Place, key: &'static str, then: Then },
    /// Paste `text`; the screen must then show `then`.
    Type { at: Place, text: String, then: Then },
    /// Press `key`, which sends every answer (the form must say Enter
    /// sends).
    Send { at: Place, key: &'static str },
}

/// What the screen must show after a step (at the step's place unless it
/// is an arrival).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Then {
    /// The cursor on this row.
    At(usize),
    /// The cursor on the Submit row (omp 19.4.9 draws the fields the
    /// cursor left as summaries, so the rows above it change in number).
    OnSubmit,
    /// The form at this place: a question as the record asks it, with no
    /// text entry open (and Codex's count of the questions still without
    /// an answer), or the review listing every answer.
    Arrive(Place),
    /// This row marked (`on`) or not.
    Mark { row: usize, on: bool },
    /// The text entry open and empty.
    EntryOpen,
    /// The text entry shows this text.
    Entry(String),
    /// No entry open and this row holds this text (and is marked when
    /// `marked`).
    Holds { row: usize, text: String, marked: bool },
}

/// The steps that bring the marks of `rows` to what they should be: for
/// each one that differs, the cursor onto it and `key` (Space or Enter
/// toggles it).
pub(crate) fn reconcile(at: Place, f: &Form, rows: impl Iterator<Item = (usize, bool)>, key: &'static str) -> Vec<Step> {
    let mut out = Vec::new();
    for (row, on) in rows {
        if f.marks.get(row).copied().unwrap_or(false) != on {
            out.push(Step::Cursor { at, row });
            out.push(Step::Key { at, key, then: Then::Mark { row, on } });
        }
    }
    out
}

/// The cursor's row: the option under it, or (`options.len()`) the Submit
/// row.
pub(crate) fn cursor(d: &Dialog) -> Option<usize> {
    if d.on_submit {
        return Some(d.options.len());
    }
    d.selected
}

/// An answer's pieces as a review lists them (choices and text, joined
/// with ", "), white space taken out, sorted: a review row and a walk's
/// answer compare equal whatever order the agent lists them in.
fn pieces(s: &str) -> Vec<String> {
    let mut v: Vec<String> = s.split(',').map(bare).filter(|p| !p.is_empty()).collect();
    v.sort();
    v
}

/// What the last step was, for [`Walk::stalled`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Last {
    Nothing,
    Arrows,
    Other,
    Sent,
}

/// Answering an agy, Codex, opencode or omp question form: one question
/// at a time, the keys for each from the screen shown when the walk gets
/// there, each step only when the screen shows what the last one should
/// have made ([`Walk`]).
#[derive(Debug, Clone)]
pub struct AskWalk {
    agent: FormAgent,
    questions: Vec<Question>,
    wants: Vec<Want>,
    /// The question being answered.
    page: usize,
    /// Its steps are planned (`steps` holds the rest).
    planned: bool,
    steps: VecDeque<Step>,
    /// What the last step should make the screen show, where it was done.
    expect: Option<(Place, Then)>,
    /// The dialog as it was before the last step: the same dialog read
    /// again means not redrawn yet.
    before: Option<Dialog>,
    last: Last,
}

impl AskWalk {
    /// The walk that answers the form `d` (checked with [`offer`]) asking
    /// `questions` with `answers` (one per question; text prepared as a
    /// prompt's: `super::answer_text`). Refused before any key as
    /// [`wants`] says.
    pub fn answer(d: &Dialog, questions: &[Question], answers: &[AnswerItem]) -> Result<AskWalk, (NotSentReason, &'static str)> {
        let Some(f) = &d.form else {
            return Err((NotSentReason::AnswerInTerminal, "this dialog is answered in the terminal"));
        };
        let wants = wants(questions, answers, f.types_text)?;
        Ok(AskWalk {
            agent: f.agent,
            questions: questions.to_vec(),
            wants,
            page: 0,
            planned: false,
            steps: VecDeque::new(),
            expect: None,
            before: None,
            last: Last::Nothing,
        })
    }

    fn plan(&self, d: &Dialog, f: &Form) -> Result<Vec<Step>, (NotSentReason, &'static str)> {
        let (k, qs, ws) = (self.page, self.questions.as_slice(), self.wants.as_slice());
        match self.agent {
            FormAgent::Agy => super::agy::plan(k, qs, ws, d, f),
            FormAgent::Codex => super::codex::plan(k, qs, ws, d, f),
            FormAgent::Opencode => super::opencode::plan(k, qs, ws, d, f),
            FormAgent::Omp => super::pi::plan(qs, ws, d, f),
        }
    }

    /// Whether the screen shows what the last step should have made.
    fn met(&self, d: &Dialog, f: &Form, at: Place, then: &Then) -> bool {
        let here = f.place == Some(at);
        match then {
            Then::At(row) => here && cursor(d) == Some(*row),
            Then::OnSubmit => here && d.on_submit,
            Then::Mark { row, on } => here && f.entry.is_none() && f.marks.get(*row) == Some(on),
            Then::EntryOpen => here && f.entry.as_deref() == Some(""),
            Then::Entry(t) => here && f.entry.as_deref().is_some_and(|e| bare(e) == bare(t)),
            Then::Holds { row, text, marked } => {
                here && f.entry.is_none()
                    && f.texts.get(*row).and_then(|x| x.as_deref()).is_some_and(|x| bare(x) == bare(text))
                    && (!marked || f.marks.get(*row) == Some(&true))
            }
            Then::Arrive(p) => self.arrived(d, f, *p),
        }
    }

    /// The form shows place `p` as the walk expects it on arrival.
    fn arrived(&self, d: &Dialog, f: &Form, p: Place) -> bool {
        if f.place != Some(p) || f.entry.is_some() {
            return false;
        }
        match p {
            Place::Question(k) => {
                k < self.questions.len() && shows(d, f, &self.questions[k]) && f.unanswered.is_none_or(|u| u + k == f.count)
            }
            Place::Review => {
                f.review.len() == self.questions.len()
                    && f.review.iter().zip(&self.questions).zip(&self.wants).all(|((r, q), w)| {
                        let name = q.header.as_deref().unwrap_or(&q.text);
                        let mut given: Vec<String> = w.choices.iter().map(|c| q.options[*c].label.clone()).collect();
                        given.extend(w.text.clone());
                        squash(&r.question) == squash(name) && pieces(&r.answer) == pieces(&given.join(", "))
                    })
            }
        }
    }

    /// Before the key that sends: the form says Enter sends, no question
    /// is left without an answer on Codex's count, and omp's form shows
    /// every field as the walk set it.
    fn ready(&self, d: &Dialog, f: &Form) -> bool {
        f.sends
            && f.unanswered.is_none_or(|u| u <= 1)
            && match self.agent {
                FormAgent::Omp => super::pi::all_set(&self.questions, &self.wants, d, f),
                _ => true,
            }
    }
}

impl Walk for AskWalk {
    fn next(&mut self, s: &ScreenState) -> Move {
        let Some(d) = s.dialog() else {
            return Move::Stop(NotSentReason::RequestGone, "the dialog went away");
        };
        let Some(f) = d.form.as_ref().filter(|f| f.agent == self.agent) else {
            return Move::Stop(NotSentReason::AnswerInTerminal, "another dialog is shown; finish in the terminal");
        };
        if let Some((at, then)) = self.expect.clone() {
            if self.met(d, f, at, &then) {
                self.expect = None;
                if let Then::Arrive(Place::Question(k)) = then {
                    self.page = k;
                    self.planned = false;
                }
            } else if f.place == Some(at) || self.before.as_ref() == Some(d) {
                // Not redrawn yet (or still drawing): read again until the
                // caller's wait is over.
                return Move::Again;
            } else {
                return Move::Stop(NotSentReason::AnswerInTerminal, "the form did not show what Yahui expected; nothing was sent: finish in the terminal");
            }
        }
        loop {
            if !self.planned {
                match self.plan(d, f) {
                    Ok(steps) => {
                        self.steps = steps.into();
                        self.planned = true;
                    }
                    Err((r, m)) => return Move::Stop(r, m),
                }
            }
            let Some(step) = self.steps.pop_front() else {
                return Move::Stop(NotSentReason::AnswerInTerminal, "the form did not end as Yahui expected; nothing was sent: finish in the terminal");
            };
            let at = match &step {
                Step::Cursor { at, .. } | Step::Key { at, .. } | Step::Type { at, .. } | Step::Send { at, .. } => *at,
            };
            if f.place != Some(at) {
                return Move::Stop(NotSentReason::AnswerInTerminal, "the form is not where Yahui expected it; nothing was sent: finish in the terminal");
            }
            match step {
                Step::Cursor { row, .. } => {
                    let Some(from) = cursor(d) else {
                        return Move::Stop(NotSentReason::SelectionNotConfirmed, "the selection is not readable");
                    };
                    if from == row {
                        continue;
                    }
                    let then = if row == d.options.len() { Then::OnSubmit } else { Then::At(row) };
                    self.expect = Some((at, then));
                    self.before = Some(d.clone());
                    self.last = Last::Arrows;
                    return Move::Keys(arrows_for(d, from, row));
                }
                Step::Key { key, then, .. } => {
                    self.expect = Some((at, then));
                    self.before = Some(d.clone());
                    self.last = Last::Other;
                    return Move::Keys(vec![key]);
                }
                Step::Type { text, then, .. } => {
                    self.expect = Some((at, then));
                    self.before = Some(d.clone());
                    self.last = Last::Other;
                    return Move::Type(text);
                }
                Step::Send { key, .. } => {
                    if !self.ready(d, f) {
                        return Move::Stop(NotSentReason::AnswerInTerminal, "the form does not show the answers as Yahui set them; nothing was sent: finish in the terminal");
                    }
                    self.last = Last::Sent;
                    return Move::Submit(key);
                }
            }
        }
    }

    fn stalled(&self) -> (NotSentReason, &'static str) {
        match self.last {
            Last::Nothing | Last::Arrows => (NotSentReason::SelectionNotConfirmed, "the selection did not land on the option; nothing was sent"),
            Last::Other => (NotSentReason::AnswerInTerminal, "the form did not take Yahui's keys as expected; nothing was sent: finish in the terminal"),
            Last::Sent => (NotSentReason::AnswerInTerminal, "the answers were already sent"),
        }
    }
}
