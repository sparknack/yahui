//! The agent service's screen reads: what the bound agent's terminal shows
//! (input box, menu, dialog), the pending requests built from it, the
//! typing gate's screen check and answering a request by keys
//! (docs/03-agents/03.03-message-representation.md §6, §9).
//!
//! # When the screen is read (the bound)
//!
//! Never as a constant poll of every terminal. Only terminals whose agent
//! has a screen reader, whose runtime types into terminals, and whose
//! conversation is watched by some client are read in the background, and
//! only when something suggests a dialog:
//!
//! - when the terminal's published status changes (any transition), then
//!   twice more [`FOLLOW_UP`] apart (dialogs are drawn after the status
//!   changes);
//! - every [`DIALOG_EVERY`] while the last read showed a dialog, a menu
//!   (a picker a typed command opened) or no session (opencode's home),
//!   or the status is `blocked` (to see it answered, closed, changed or gone);
//! - when the record grew while the agent is not `working` (at most every
//!   [`DIALOG_EVERY`]): Codex's and omp's plan dialogs come with a record
//!   change and a `done` status;
//! - every [`DIALOG_EVERY`] while the last read showed a draft in the input
//!   box, and every [`INPUT_EVERY`] while the agent waits for input
//!   (`idle`, `done`) and the last read showed its input box (or nothing
//!   recognised): a draft typed or deleted in the terminal changes neither
//!   the status nor the record, and sending (and the "text you haven't
//!   sent" notice) depends on it. Without these a draft once seen stayed
//!   until the status changed;
//! - every [`DIALOG_EVERY`] while the last read showed a message the agent
//!   holds (agy's queue: Queued → Steering → gone), and
//!   [`FOLLOW_UP`] apart twice after a prompt or the steer key was typed
//!   while it works (the held message appears only then).
//!
//! Plus one read before a prompt is typed and the reads of an answer. Each
//! read is one backend call returning the visible screen (a few KiB), with
//! a [`READ_TIMEOUT`].

use super::*;
use yahui_agents::screen::{self as scr, AnswerStep, Dialog, DialogKind, EscMeaning, InputBox, ScreenState};

pub(super) const FOLLOW_UP: Duration = Duration::from_millis(700);
pub(super) const DIALOG_EVERY: Duration = Duration::from_millis(1000);
/// How often the input box of an agent waiting for input is read again
/// (to see a draft typed in the terminal).
pub(super) const INPUT_EVERY: Duration = Duration::from_millis(2000);
pub(super) const READ_TIMEOUT: Duration = Duration::from_secs(3);
/// How long an answer waits for its dialog to go after the confirming key.
pub(super) const CONFIRM_WAIT: Duration = Duration::from_secs(3);
/// The pause after keys before the screen is read again.
pub(super) const KEY_SETTLE: Duration = Duration::from_millis(150);

/// How long an answer to a paged dialog waits for the screen to show what
/// its last keys should have made.
const PAGE_WAIT: Duration = Duration::from_secs(2);
/// How long a message sent anyway waits for the input box after an
/// overlay's dismiss key, and how often it reads the screen meanwhile.
const DISMISS_WAIT: Duration = Duration::from_secs(1);
const DISMISS_EVERY: Duration = Duration::from_millis(100);

/// Reads after a take-back key before giving up on it (about 1.5 s).
const TAKE_BACK_READS: usize = 10;

/// Rounds of the clear keys (one line each) before giving up.
const CLEAR_ROUNDS: usize = 12;

/// Where a terminal stands with Yahui's own writes into it: how many
/// times one began or ended, and whether one is under way. Taken when a
/// screen read begins; the read overlapped a write when one was under way
/// then, or the mark changed before the read was recorded.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct WriteMark {
    pub epoch: u64,
    pub writing: bool,
}

/// How long Yahui's write stays under way after its gate is released when
/// the read after the prompt ([`AgentService::after_typed`]) does not end
/// it first (no reader, a read that fails or never runs): that read's
/// pause and its timeout, with room to spare.
pub(super) const OWN_WRITE_TAIL: Duration = Duration::from_secs(5);

/// Yahui's own writes into a terminal: from `deliver_prompt`'s first
/// write, past the gate's release, until the read after the prompt (or
/// [`OWN_WRITE_TAIL`] after the release): until the agent has redrawn its
/// emptied box, what a read sees there can still be the message.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct OwnWrite {
    epoch: u64,
    writing: bool,
    /// Set when the gate is released: the write ends by then at the latest.
    until: Option<Instant>,
}

impl OwnWrite {
    fn mark(&self) -> WriteMark {
        WriteMark { epoch: self.epoch, writing: self.writing && self.until.is_none_or(|u| Instant::now() < u) }
    }

    /// The gate is released: the write ends at the read after the prompt,
    /// or [`OWN_WRITE_TAIL`] from now.
    pub(super) fn released(&mut self) {
        if self.writing && self.until.is_none() {
            self.until = Some(Instant::now() + OWN_WRITE_TAIL);
        }
    }
}

/// What a read made during Yahui's own write is recorded as: the text it
/// saw in the input box is Yahui's message (between its paste and its
/// submit key, or until the agent redrew its emptied box), not a draft the user typed, so
/// it never turns sending off as `draft_present`. The box is recorded as
/// not known until a read made after the write.
fn without_own_text(state: ScreenState) -> ScreenState {
    match state {
        ScreenState::Input { input: InputBox::Draft } => ScreenState::Unknown { why: "own_write" },
        ScreenState::Dialog { mut dialog } if dialog.input_below == Some(InputBox::Draft) => {
            dialog.input_below = None;
            ScreenState::Dialog { dialog }
        }
        s => s,
    }
}

/// What the last read of a terminal's screen showed.
#[derive(Debug, Clone)]
pub(super) struct ScreenObs {
    pub state: ScreenState,
    /// The backend status when it was read.
    pub status: Option<String>,
    pub at: Instant,
    /// The conversation record's revision when it was read.
    pub record_rev: u64,
    /// Reads still due after a status change.
    pub follow_ups: u8,
    /// The request this dialog is (id), and when it was first seen.
    pub request: Option<(RequestId, String)>,
}

/// The id of the request a dialog is: the same while the same dialog is
/// shown to the same binding.
pub(super) fn request_id(token: &str, d: &Dialog) -> RequestId {
    let fp = format!("{token}\u{1f}{}", d.fingerprint());
    RequestId::from(format!("rq_{}", yahui_agents::follower::short_hash(fp.as_bytes()).trim_start_matches('g')))
}

fn option_kind(kind: DialogKind, label: &str) -> OptionKind {
    let l = label.to_ascii_lowercase();
    match kind {
        DialogKind::Question => OptionKind::Submit,
        _ if l.contains("don't ask again") || l.contains("always") => OptionKind::AllowAlways,
        _ if l.starts_with("yes") || l.starts_with("approve") || l.starts_with("allow") => OptionKind::AllowOnce,
        _ if l.starts_with("no") || l.starts_with("deny") || l.starts_with("reject") => OptionKind::RejectOnce,
        _ => OptionKind::Other,
    }
}

/// The option id of the n-th shown option (0-based) and back.
pub(super) fn option_id(i: usize) -> OptionId {
    OptionId::from(format!("o{}", i + 1))
}
fn option_index(id: &str) -> Option<usize> {
    id.strip_prefix('o')?.parse::<usize>().ok()?.checked_sub(1)
}
/// The id of the Esc option (shown where Esc's meaning is a known, safe
/// cancel: omp).
const ESC_OPTION: &str = "esc";

/// The options a session's request offers, with their places in
/// [`Dialog::options`]: not a row shown but not offered (`hidden`), not one
/// that leaves the session (`ends_agent`: nothing in Yahui ends the agent
/// process). Each is offered under [`scr::ShownOption::id`] and answered
/// by its form ([`AgentService::carry_out`]).
pub(super) fn offered(d: &Dialog) -> impl Iterator<Item = (usize, &scr::ShownOption)> {
    d.options.iter().enumerate().filter(|(_, o)| !o.hidden && !o.ends_agent)
}

/// The request a dialog is, with what the record says it is about.
pub(super) fn request_of(id: RequestId, since: &str, d: &Dialog, record: Option<&yahui_agents::Projection>) -> Request {
    let kind = match d.kind {
        DialogKind::Permission => RequestKind::Permission,
        DialogKind::Question => RequestKind::Question,
        DialogKind::PlanApproval => RequestKind::PlanApproval,
        DialogKind::ModeExit => RequestKind::ModeExit,
        DialogKind::Trust => RequestKind::Trust,
        DialogKind::Other => RequestKind::Other,
    };
    let mut options: Vec<RequestOption> = offered(d)
        .map(|(i, o)| RequestOption {
            id: OptionId::from(o.id(i)),
            label: o.label.clone(),
            // The kind its reader gives it; else the words decide.
            kind: o.kind.clone().unwrap_or_else(|| option_kind(d.kind, &o.label)),
            description: o.description.clone(),
            takes_text: o.takes_text.then_some(true),
            scope: None,
            rule: None,
        })
        .collect();
    // Esc where its meaning is a safe cancel, unless the dialog offers its
    // own Esc option (a key its legend names).
    if d.esc == EscMeaning::Cancel && !options.iter().any(|o| o.id.as_str() == ESC_OPTION) {
        options.push(RequestOption {
            id: OptionId::from(ESC_OPTION),
            label: "Cancel".into(),
            kind: OptionKind::Cancel,
            description: Some("Esc".into()),
            takes_text: None,
            scope: None,
            rule: None,
        });
    }
    // What it is about (the command, the paths) and the card's text: why
    // the agent asks, the question, a trust dialog's other lines, as the
    // screen shows them (as a launch's ask has them).
    let (subject, message) = d.request_parts();
    // A question form answered in one action: the record's questions, one
    // answer each, sent with the submit option (`check_pages` let it be
    // answered only when they are the dialog's: the one open call of the
    // turn the form matches, `pages::matched_call`); the form's option that
    // ends it without the answers ("Chat about this") beside it.
    let matched = (scr::pages::answered_together(d) && d.answerable()).then(|| record.and_then(|p| scr::pages::matched_call(d, p).ok())).flatten();
    let paged = matched.as_ref().map(|c| c.questions.clone());
    // A question form of agy, Codex, opencode or omp ([`scr::ask`]): its
    // questions (the record's, else the screen's: `scr::ask::questions`),
    // the same way.
    let paged = paged.or_else(|| (d.form.is_some() && d.answerable()).then(|| scr::ask::questions(d, record)).flatten());
    if paged.is_some() {
        options = vec![RequestOption {
            id: OptionId::from(SUBMIT_OPTION),
            label: "Submit".into(),
            kind: OptionKind::Submit,
            description: None,
            takes_text: None,
            scope: None,
            rule: None,
        }];
        if let Some(i) = d.pages.as_ref().and_then(|p| p.declines).filter(|i| *i < d.options.len()) {
            options.push(RequestOption {
                id: option_id(i),
                label: d.options[i].label.clone(),
                kind: OptionKind::Decline,
                description: d.options[i].description.clone(),
                takes_text: None,
                scope: None,
                rule: None,
            });
        }
    }
    // omp's form keeps its Esc cancel beside the submit option.
    if paged.is_some() && d.form.is_some() && d.esc == EscMeaning::Cancel {
        options.push(RequestOption {
            id: OptionId::from(ESC_OPTION),
            label: "Cancel".into(),
            kind: OptionKind::Cancel,
            description: Some("Esc".into()),
            takes_text: None,
            scope: None,
            rule: None,
        });
    }
    // Several collapsed questions (answered in the terminal): each one from
    // the record.
    let several = d.kind == DialogKind::Question && !d.subject.is_empty() && d.progress.as_deref().is_some_and(|p| p.ends_with(" questions"));
    let questions = if let Some(qs) = paged.clone() {
        qs
    } else if several {
        let all = record.map(pending_async).unwrap_or_default();
        // The ones the screen counts (`fill_collapsed`): the last ones.
        let skip = all.len().saturating_sub(d.subject.len() + 1);
        all.into_iter()
            .skip(skip)
            .enumerate()
            .map(|(k, (_, mut q))| {
                q.id = QuestionId::from(format!("q{}", k + 1));
                for (j, o) in q.options.iter_mut().enumerate() {
                    o.id = if k == 0 { option_id(j) } else { OptionId::from(format!("q{}o{}", k + 1, j + 1)) };
                }
                q.allows_text = None;
                q
            })
            .collect()
    } else if d.kind == DialogKind::Question {
        vec![Question {
            id: QuestionId::from("q1"),
            text: d.question.clone().unwrap_or_default(),
            header: None,
            options: offered(d).map(|(i, o)| QuestionOption { id: OptionId::from(o.id(i)), label: o.label.clone(), description: o.description.clone(), preview: None }).collect(),
            multi_select: Some(false),
            allows_text: d.options.iter().any(|o| o.takes_text).then_some(true),
            secret: None,
            value_type: None,
            required: None,
        }]
    } else {
        Vec::new()
    };
    let (unavailable, detail) = if (scr::pages::answered_together(d) || d.form.is_some()) && d.answerable() && paged.is_none() {
        (Some(UnavailableReason::AnswerInTerminal), Some("question_not_in_record".to_owned()))
    } else if d.answerable() {
        (None, None)
    } else {
        (Some(UnavailableReason::AnswerInTerminal), Some(d.answer_in_terminal.unwrap_or("selection_unreadable").to_owned()))
    };
    Request {
        id,
        kind,
        // A dialog whose question is all it says (Claude's usage-limit menu) has no title.
        title: (!d.title.is_empty()).then(|| d.title.clone()),
        message: (!message.is_empty()).then(|| Body::inline(message.join("\n\n"))),
        // An asynchronous question is about its own call, not the latest running tool (the turn goes on:
        // a shell started after it was shown as "exec · Waiting for your answer", seen live).
        // A form whose questions are the screen's: the call they are asked for.
        tool_call: matched.map(|c| c.item).or_else(|| d.form.as_ref().and_then(|f| f.origin.clone())).or_else(|| record.and_then(|p| {
            let asked = (d.kind == DialogKind::Question)
                .then(|| pending_async(p).into_iter().rev().find(|(_, q)| d.question.as_deref() == Some(q.text.as_str())).map(|(id, _)| id))
                .flatten();
            asked.or_else(|| about(p, d.kind))
        })),
        subject: (subject != RequestSubject::default()).then_some(subject),
        options,
        questions,
        requester: None,
        created_at: Some(since.to_owned()),
        deadline: None,
        default_option: None,
        // A queued question (Codex 0.172's asynchronous one): the agent keeps working meanwhile.
        blocking: Some(d.opens_with.is_none()),
        unavailable,
        unavailable_detail: detail,
        // The form's write-in rows take the text Yahui types (where the
        // runtime can paste: `read_screen`).
        // A collapsed question's "Other" too (`collapsed_text`: refused
        // before any key where the runtime cannot paste).
        types_text: ((paged.is_some() && (d.pages.as_ref().is_some_and(|p| p.types_text) || d.form.as_ref().is_some_and(|f| f.types_text)))
            || (d.opens_with.is_some() && d.answerable() && d.options.iter().any(|o| o.takes_text)))
        .then_some(true),
        answer_by: paged.is_some().then_some(AnswerBy::Questions),
    }
}

/// The record's item a dialog is about: the latest running tool call
/// (permission, question), or the latest plan (plan approval).
fn about(p: &yahui_agents::Projection, kind: DialogKind) -> Option<ItemId> {
    let (items, _, _) = p.page(None, 40);
    items.iter().rev().find_map(|it| {
        let ItemBody::ToolCall(t) = &it.body else { return None };
        let plan = t.kind == ToolKind::Plan || matches!(t.display, Some(ToolDisplay::Plan { .. }));
        let running = matches!(t.state, ToolState::Running | ToolState::Preparing);
        let hit = match kind {
            DialogKind::PlanApproval | DialogKind::ModeExit => plan,
            // Codex 0.172's asynchronous question: its call ends at once.
            DialogKind::Question if t.name == "request_user_input_async" => true,
            DialogKind::Question => running && (matches!(t.display, Some(ToolDisplay::Question { .. })) || t.kind == ToolKind::Other),
            _ => running,
        };
        hit.then(|| it.id.clone())
    })
}

/// A collapsed question (Codex 0.172's queued asynchronous question): a
/// question dialog the screen shows only as "N question(s)", with no text
/// and no options.
pub(super) fn is_collapsed(d: &Dialog) -> bool {
    d.kind == DialogKind::Question
        && d.question.is_none()
        && d.options.is_empty()
        && d.progress.as_deref().is_some_and(|p| p.ends_with(" question") || p.ends_with(" questions"))
}

/// The asynchronous questions of the current turn that the record has no
/// answer for, in order: (their call's item, the question). Codex drops
/// unanswered ones when the turn ends.
pub(super) fn pending_async(p: &yahui_agents::Projection) -> Vec<(ItemId, Question)> {
    // Only a running turn's: Codex drops a turn's queued questions when it ends (measured with 0.172),
    // and while a new turn's first record line is not read yet the current turn is the ended one,
    // whose unanswered question would otherwise fill the new panel (seen live: the previous turn's
    // options on the card for a few seconds).
    if !matches!(p.current_turn().map(|t| &t.state), Some(yahui_protocol::agent::TurnState::Running)) {
        return Vec::new();
    }
    let turn = p.current_turn_id().cloned();
    let (items, _, _) = p.page(None, 80);
    let mut out = Vec::new();
    for it in items.iter().filter(|it| it.turn_id.is_some() && it.turn_id == turn) {
        let ItemBody::ToolCall(t) = &it.body else {
            continue;
        };
        // A call Codex refused (arguments it could not parse) asked nothing.
        if t.name != "request_user_input_async" || t.state == ToolState::Failed {
            continue;
        }
        let Some(ToolDisplay::Question { questions, answers }) = &t.display else {
            continue;
        };
        for q in questions {
            if !answers.iter().any(|a| a.question_id.as_ref() == Some(&q.id)) {
                out.push((it.id.clone(), q.clone()));
            }
        }
    }
    out
}

/// Fills a collapsed question from the record: the first pending
/// question's text and options (numbered as Codex shows them when opened,
/// with Codex's "Other" last: a typed answer, given in the terminal), the
/// other pending questions' texts as its subject (so the request changes
/// when they do).
///
/// The screen counts the questions Codex still holds. The record can hold
/// more: a question skipped in the terminal (⌃], nothing recorded) or an
/// answer queued behind the running turn (recorded once it is sent) leaves
/// Codex's queue first; Codex keeps the rest in their order, so the last
/// ones the screen counts are taken. Answering checks the opened editor
/// shows that very question (`opened_matches`) before any choice is made.
/// The record can hold fewer (the panel can be drawn before the record
/// line is written): nothing is filled, `question_not_in_record`, and the
/// next read (every [`DIALOG_EVERY`] while a dialog is shown) fills it once
/// the record has caught up.
pub(super) fn fill_collapsed(d: &mut Dialog, record: Option<&yahui_agents::Projection>) {
    let n: usize = d.progress.as_deref().and_then(|p| p.split(' ').next()).and_then(|n| n.parse().ok()).unwrap_or(0);
    let pending = record.map(pending_async).unwrap_or_default();
    if n == 0 || pending.len() < n {
        d.answer_in_terminal.get_or_insert("question_not_in_record");
        return;
    }
    let pending = &pending[pending.len() - n..];
    let (_, first) = &pending[0];
    d.question = Some(first.text.clone());
    d.options = first
        .options
        .iter()
        .enumerate()
        .map(|(i, o)| scr::ShownOption {
            label: o.label.clone(),
            digit: Some(i as u32 + 1),
            key: None,
            description: o.description.clone(),
            takes_text: false,
            ends_agent: false,
            ..Default::default()
        })
        .collect();
    if d.options.is_empty() {
        d.answer_in_terminal.get_or_insert("no_options");
    } else {
        let k = d.options.len() as u32 + 1;
        d.options.push(scr::ShownOption { label: "Other".into(), digit: Some(k), key: None, description: None, takes_text: true, ends_agent: false, ..Default::default() });
    }
    d.subject = pending[1..].iter().map(|(_, q)| q.text.clone()).collect();
}

/// The text of a one-question answer: the option's (`RequestAnswer.text`)
/// or the question's (`AnswerItem.text`), when not empty.
fn answer_text_of(ans: &yahui_protocol::agent::RequestAnswer) -> Option<&str> {
    ans.text.as_deref().filter(|t| !t.is_empty()).or_else(|| ans.answers.iter().find_map(|a| a.text.as_deref().filter(|t| !t.is_empty())))
}

/// The text Yahui types into a collapsed question's "Other" (`takes_text`:
/// the option chosen is it), checked before any key: `None` for a preset
/// option, which takes no text. "Other" needs text, a terminal whose
/// runtime pastes (`agent.paste`), and text a prompt could hold
/// ([`scr::answer_text`]) on one line.
pub(super) fn collapsed_text(takes_text: bool, text: Option<&str>, paste: bool) -> Result<Option<String>, ApiError> {
    if !takes_text {
        return match text {
            Some(_) => Err(not_sent(NotSentReason::TextUnsupported, None, "this option takes no text")),
            None => Ok(None),
        };
    }
    let Some(t) = text else {
        return Err(not_sent(NotSentReason::OptionGone, None, "\"Other\" is answered with text"));
    };
    if !paste {
        return Err(not_sent(NotSentReason::TextUnsupported, None, "this terminal cannot paste the answer's text; answer in the terminal"));
    }
    let t = scr::answer_text(t).map_err(|r| refusal(ApiErrorCode::Unknown("invalid_input".into()), &r.word(), "the answer's text cannot be typed"))?;
    if t.contains(['\n', '\t']) {
        return Err(not_sent(NotSentReason::TextUnsupported, None, "the question's \"Other\" takes one line: no line breaks or tabs"));
    }
    Ok(Some(t))
}

/// Whether `opened` (the dialog the open key showed) is the collapsed
/// question `d` was filled with: the same question text and the same
/// options in order ("Other" last in both).
fn opened_matches(d: &Dialog, opened: &Dialog) -> bool {
    opened.kind == DialogKind::Question
        && opened.opens_with.is_none()
        && opened.answerable()
        && opened.question.as_deref().map(scr::squash) == d.question.as_deref().map(scr::squash)
        && opened.options.len() == d.options.len()
        && opened.options.iter().zip(&d.options).all(|(a, b)| scr::squash(&a.label) == scr::squash(&b.label) && a.takes_text == b.takes_text)
}

/// Checks a question form ([`scr::pages`]: on any of its questions or its
/// review) against the record: answered in one action only when it is the
/// questions of exactly one open call of the current turn
/// ([`scr::pages::matched_call`]); otherwise in the terminal, with the
/// reason. The record can lag the dialog: the next read (every
/// [`DIALOG_EVERY`] while a dialog is shown) checks again.
pub(super) fn check_pages(d: &mut Dialog, record: Option<&yahui_agents::Projection>) {
    if !scr::pages::answered_together(d) || d.answer_in_terminal.is_some() {
        return;
    }
    d.answer_in_terminal = match record {
        Some(p) => scr::pages::matched_call(d, p).err(),
        None => Some("question_not_in_record"),
    };
}

/// A question form read before its call was in the record
/// (`question_not_in_record`: a new watch reads the screen before it reads
/// the record) checked again against the record as it is now, each time
/// the record is brought up to date ([`check_pages`], `scr::ask::check`);
/// any other state as it is.
pub(super) fn recheck(state: &mut ScreenState, record: Option<&yahui_agents::Projection>) {
    let ScreenState::Dialog { dialog } = state else { return };
    if dialog.answer_in_terminal != Some("question_not_in_record") || record.is_none() {
        return;
    }
    if scr::pages::answered_together(dialog) {
        dialog.answer_in_terminal = None;
        check_pages(dialog, record);
    } else if dialog.form.is_some() {
        dialog.answer_in_terminal = None;
        scr::ask::check(dialog, record);
    }
}

/// The request a stored read is, after [`recheck`] (a form whose
/// questions are the screen's is another request once they are asked for
/// a call: [`scr::ask::Form::origin`] is part of its identity): its id
/// again, seen from now when it changed.
pub(super) fn renew_request(o: &mut ScreenObs, token: Option<&BindingToken>) {
    let (Some(d), Some(tok)) = (o.state.dialog(), token) else { return };
    let id = request_id(tok.as_str(), d);
    if o.request.as_ref().is_some_and(|(r, _)| *r != id) {
        o.request = Some((id, crate::time::now_rfc3339()));
    }
}

/// Whether a screen read shows no dialog its reader knows, for a question
/// only the record shows (03.03 §6): nothing recognised, the input box
/// without a draft, or a dialog of a kind the reader does not know. A read
/// that failed shows nothing, and the box during Yahui's own write is
/// Yahui's text; a menu, a draft and a view without a session are what
/// they are.
pub(super) fn no_known_dialog(state: &ScreenState) -> bool {
    match state {
        ScreenState::Unknown { why } => !matches!(*why, "read_failed" | "own_write"),
        ScreenState::Input { input } => *input != InputBox::Draft,
        ScreenState::Dialog { dialog } => dialog.kind == DialogKind::Other && dialog.answer_in_terminal == Some("unknown_dialog"),
        ScreenState::Menu { .. } | ScreenState::NoSession { .. } => false,
    }
}

/// The question the record says the agent asks, as a request answered in
/// the terminal (03.03 §6 "A question only the record shows"): the one
/// open question call of the current turn ([`scr::pages::open_calls`]),
/// every question with options; none for no such call, or several. Its id
/// comes from the binding `token` and the call. When it stands (the
/// screen, the status, the binding) is the caller's.
pub(super) fn record_question(token: &str, record: &yahui_agents::Projection) -> Option<Request> {
    let [call] = <[scr::pages::OpenCall; 1]>::try_from(scr::pages::open_calls(record)).ok()?;
    if call.questions.iter().any(|q| q.options.is_empty()) {
        return None;
    }
    let key = format!("{token}\u{1f}record\u{1f}{}", call.item);
    let id = RequestId::from(format!("rq_{}", yahui_agents::follower::short_hash(key.as_bytes()).trim_start_matches('g')));
    // One question: its options, with its own ids, are the request's (the
    // card lists them); several: each question carries its own.
    let options = match call.questions.as_slice() {
        [q] => q
            .options
            .iter()
            .map(|o| RequestOption {
                id: o.id.clone(),
                label: o.label.clone(),
                kind: OptionKind::Submit,
                description: o.description.clone(),
                takes_text: None,
                scope: None,
                rule: None,
            })
            .collect(),
        _ => Vec::new(),
    };
    Some(Request {
        id,
        kind: RequestKind::Question,
        title: None,
        message: None,
        created_at: record.item(&call.item).and_then(|it| it.created_at.clone()),
        tool_call: Some(call.item),
        subject: None,
        options,
        questions: call.questions,
        requester: None,
        deadline: None,
        default_option: None,
        blocking: Some(true),
        unavailable: Some(UnavailableReason::AnswerInTerminal),
        unavailable_detail: Some("unknown_dialog".to_owned()),
        types_text: None,
        answer_by: None,
    })
}

/// The option of a paged dialog's request (`answer_by: questions`): it
/// sends the answers given for every question.
const SUBMIT_OPTION: &str = "submit";

/// Whether a background read of this terminal is due.
pub(super) fn due(obs: Option<&ScreenObs>, status: Option<&str>, record_rev: u64, held: bool) -> bool {
    let Some(o) = obs else { return true };
    let age = o.at.elapsed();
    if held && status == Some("working") && age >= DIALOG_EVERY {
        return true;
    }
    if o.status.as_deref() != status {
        return true;
    }
    if o.follow_ups > 0 && age >= FOLLOW_UP {
        return true;
    }
    if (matches!(o.state, ScreenState::Dialog { .. } | ScreenState::Menu { .. } | ScreenState::NoSession { .. }) || status == Some("blocked")) && age >= DIALOG_EVERY {
        return true;
    }
    // A draft: is it still there (deleted in the terminal)?
    if matches!(o.state, ScreenState::Input { input: InputBox::Draft }) && age >= DIALOG_EVERY {
        return true;
    }
    // Waiting for input, or no status (the box shown decides sending): has
    // a draft been typed in the terminal?
    if matches!(status, Some("idle") | Some("done") | Some("unknown")) && matches!(o.state, ScreenState::Input { .. } | ScreenState::Unknown { .. }) && age >= INPUT_EVERY {
        return true;
    }
    o.record_rev != record_rev && status != Some("working") && age >= DIALOG_EVERY
}

/// Marks a terminal quiet until dropped: [`AgentService::observe`] records
/// no read of it (Yahui is changing its screen with keys).
pub(super) struct Quiet<'a>(&'a AgentService, TerminalId);

impl<'a> Quiet<'a> {
    pub(super) fn mark(svc: &'a AgentService, t: &TerminalId) -> Self {
        svc.inner.lock().unwrap().quiet.insert(t.clone());
        Quiet(svc, t.clone())
    }
}

impl Drop for Quiet<'_> {
    fn drop(&mut self) {
        self.0.inner.lock().unwrap().quiet.remove(&self.1);
    }
}

/// A refusal of an answer: nothing answered; `reason` in
/// `error.details.reason` (and `current_request_id` when another request
/// is shown).
pub(super) fn not_sent(reason: NotSentReason, current: Option<RequestId>, msg: &str) -> ApiError {
    let code = match reason {
        NotSentReason::RequestGone | NotSentReason::RequestChanged => ApiErrorCode::TargetStale,
        NotSentReason::DialogUnreadable | NotSentReason::AnswerInTerminal => ApiErrorCode::CapabilityUnavailable,
        _ => ApiErrorCode::Unknown("invalid_input".into()),
    };
    let mut e = refusal(code, reason.as_str(), msg);
    if let (Some(c), Some(d)) = (current, e.details.as_mut()) {
        d.insert("current_request_id".into(), serde_json::Value::String(c.to_string()));
    }
    e
}

impl AgentService {
    /// Reads and classifies a terminal's screen with the agent's reader. A
    /// collapsed question gets its text and options from the record of the
    /// conversation bound to `terminal` ([`fill_collapsed`]); a paged
    /// dialog is checked against it ([`check_pages`]).
    ///
    /// With the state comes the terminal's [`WriteMark`] when the read
    /// began, for [`AgentService::observe`].
    pub(super) async fn read_screen(&self, terminal: &TerminalId, session: &str, native: &str, reader: scr::Reader) -> Result<(ScreenState, WriteMark), ApiError> {
        let begun = self.write_mark(terminal);
        let backend: Arc<dyn Backend> = self.engine.backend().clone();
        let text = tokio::time::timeout(READ_TIMEOUT, backend.terminal_screen(session, native))
            .await
            .map_err(|_| api(ApiErrorCode::ReaderUnavailable, "the screen read timed out", Retry::Safe))??;
        let screen = if text.ansi { scr::Screen::from_ansi(&text.text) } else { scr::Screen::from_text(&text.text) };
        let mut state = reader(&screen);
        if let ScreenState::Dialog { dialog } = &mut state {
            if is_collapsed(dialog) {
                self.with_record(terminal, |p| fill_collapsed(dialog, p));
            } else if scr::pages::answered_together(dialog) {
                self.with_record(terminal, |p| check_pages(dialog, p));
                // Typed answers go as a paste of their own: only where the
                // runtime pastes without submitting.
                if let Some(p) = dialog.pages.as_mut().filter(|p| p.types_text) {
                    p.types_text = self
                        .engine
                        .locate(IdKind::Terminal, terminal.as_str())
                        .is_some_and(|(rt, _)| rt.capabilities.iter().any(|k| k == crate::backend::AGENT_PASTE_CAPABILITY));
                }
            } else if dialog.form.is_some() {
                // agy's, Codex's, opencode's and omp's forms ([`scr::ask`]).
                self.with_record(terminal, |p| scr::ask::check(dialog, p));
                if let Some(f) = dialog.form.as_mut().filter(|f| f.types_text) {
                    f.types_text = self
                        .engine
                        .locate(IdKind::Terminal, terminal.as_str())
                        .is_some_and(|(rt, _)| rt.capabilities.iter().any(|k| k == crate::backend::AGENT_PASTE_CAPABILITY));
                }
            }
        }
        // Kept for the status line (model and effort as shown).
        let mut inner = self.inner.lock().unwrap();
        if inner.shown.len() >= 64 && !inner.shown.contains_key(native) {
            inner.shown.clear();
        }
        inner.shown.insert(native.to_owned(), Arc::new(screen));
        Ok((state, begun))
    }

    /// The terminal's [`WriteMark`] now.
    pub(super) fn write_mark(&self, t: &TerminalId) -> WriteMark {
        self.inner.lock().unwrap().writes.get(t).map(OwnWrite::mark).unwrap_or_default()
    }

    /// Yahui begins writing a message into the terminal (under its gate);
    /// it stays under way past the gate's release ([`OwnWrite`]).
    pub(super) fn begin_write(&self, t: &TerminalId) {
        let mut inner = self.inner.lock().unwrap();
        let m = inner.writes.entry(t.clone()).or_default();
        m.epoch += 1;
        m.writing = true;
        m.until = None;
    }

    /// The read after the prompt is about to be made: Yahui's write is
    /// over, if its gate was released (a later send that holds the gate
    /// now keeps its own). A read begun before this still overlapped it.
    pub(super) fn end_write(&self, t: &TerminalId) {
        let mut inner = self.inner.lock().unwrap();
        if let Some(m) = inner.writes.get_mut(t).filter(|m| m.writing && m.until.is_some()) {
            m.epoch += 1;
            m.writing = false;
            m.until = None;
        }
    }

    /// `f` on the record of the conversation bound to `terminal` (none when
    /// nothing is bound or the record is not read).
    fn with_record<R>(&self, terminal: &TerminalId, f: impl FnOnce(Option<&yahui_agents::Projection>) -> R) -> R {
        let rd = {
            let inner = self.inner.lock().unwrap();
            inner.convs.values().find(|c| c.parent.is_none() && c.terminal.as_ref() == Some(terminal)).and_then(|c| c.reader.clone())
        };
        let guard = rd.as_ref().map(|r| r.lock().unwrap());
        f(guard.as_ref().and_then(|g| g.follower.as_ref()).map(|f| f.projection()))
    }

    /// Records what a read showed (for live state and capabilities).
    /// `begun`: the terminal's [`WriteMark`] when the read began. A read
    /// that overlapped Yahui's own write (one under way when it began, or
    /// begun or ended before it is recorded here) records no draft
    /// ([`without_own_text`]); the caller still acts on what it saw.
    pub(super) fn observe(&self, t: &TerminalId, token: Option<&BindingToken>, state: ScreenState, begun: WriteMark, status: Option<String>, record_rev: u64) {
        let mut inner = self.inner.lock().unwrap();
        if inner.quiet.contains(t) {
            return;
        }
        let now = inner.writes.get(t).map(OwnWrite::mark).unwrap_or_default();
        let own = begun.writing || begun != now;
        let state = if own { without_own_text(state) } else { state };
        // A menu or picker in the terminal (`/resume`'s picker switches
        // between sessions the process already holds): a session check no
        // longer stands; sending waits for the next proof.
        if !own && matches!(state, ScreenState::Menu { .. }) {
            if let Some(c) = inner.checked.remove(t) {
                info!(terminal = %t, "a menu in the terminal ends the session check");
                if let Some(b) = inner.bindings.get_mut(t) {
                    b.moved = Some(Moved::Unclear(c.session));
                }
            }
        }
        let prev = inner.screens.remove(t);
        let follow_ups = match &prev {
            Some(p) if p.status == status => p.follow_ups.saturating_sub(1),
            _ => 2,
        };
        let request = match (state.dialog(), token) {
            (Some(d), Some(tok)) => {
                let id = request_id(tok.as_str(), d);
                let since = prev
                    .as_ref()
                    .and_then(|p| p.request.clone())
                    .filter(|(pid, _)| *pid == id)
                    .map(|(_, s)| s)
                    .unwrap_or_else(crate::time::now_rfc3339);
                Some((id, since))
            }
            _ => None,
        };
        if prev.as_ref().map(|p| p.state.word()) != Some(state.word()) {
            debug!(terminal = %t, screen = state.word(), "agent screen");
        }
        inner.screens.insert(t.clone(), ScreenObs { state, status, at: Instant::now(), record_rev, follow_ups, request });
    }

    /// Background reads (see the module docs for when).
    pub(super) async fn screen_tick(self: &Arc<Self>) {
        struct Due {
            t: TerminalId,
            session: String,
            native: String,
            reader: scr::Reader,
            token: Option<BindingToken>,
            status: Option<String>,
            rev: u64,
        }
        let cands: Vec<(TerminalId, &'static AgentDef, Option<BindingToken>, u64)> = {
            let inner = self.inner.lock().unwrap();
            inner
                .convs
                .values()
                .filter(|c| c.parent.is_none() && c.agent.screen.is_some())
                .filter_map(|c| {
                    let t = c.terminal.clone()?;
                    let r = c.reader.as_ref()?.try_lock().ok()?;
                    if !r.watches.iter().any(|(w, _)| !w.is_closed()) {
                        return None;
                    }
                    let rev = r.follower.as_ref().map_or(0, |f| f.projection().revision());
                    Some((t, c.agent, c.binding.clone(), rev))
                })
                .collect()
        };
        let mut due_list = Vec::new();
        for (t, def, token, rev) in cands {
            let Some(term) = self.engine.terminal(t.as_str()) else { continue };
            let Some((rt, native)) = self.engine.locate(IdKind::Terminal, t.as_str()) else { continue };
            if !rt.live || !rt.capabilities.iter().any(|k| k == AGENT_INPUT_CAPABILITY) {
                continue;
            }
            let status = term.status.as_ref().map(|s| s.state.clone());
            let is_due = {
                let inner = self.inner.lock().unwrap();
                let held = def.queue.zip(inner.shown.get(&native)).is_some_and(|(f, s)| !f(s).is_empty());
                due(inner.screens.get(&t), status.as_deref(), rev, held)
            };
            if is_due {
                due_list.push(Due { t, session: rt.session, native, reader: def.screen.expect("filtered"), token, status, rev });
            }
        }
        let mut set = tokio::task::JoinSet::new();
        for d in due_list {
            let this = self.clone();
            set.spawn(async move {
                match this.read_screen(&d.t, &d.session, &d.native, d.reader).await {
                    Ok((state, begun)) => this.observe(&d.t, d.token.as_ref(), state, begun, d.status, d.rev),
                    Err(e) => {
                        debug!(terminal = %d.t, error = %e, "screen read failed");
                        this.observe(&d.t, d.token.as_ref(), ScreenState::Unknown { why: "read_failed" }, this.write_mark(&d.t), d.status, d.rev);
                    }
                }
            });
        }
        while set.join_next().await.is_some() {}
    }

    /// Before a new watch's snapshot: reads the bound terminal's screen
    /// when the last read is missing or was made under another status (a
    /// conversation nobody watched has no background reads).
    pub(super) async fn screen_for_snapshot(&self, id: &ConversationId) {
        let (t, reader, token) = {
            let inner = self.inner.lock().unwrap();
            let Some(c) = inner.convs.get(id) else { return };
            let (Some(t), Some(reader), None) = (c.terminal.clone(), c.agent.screen, &c.parent) else { return };
            (t, reader, c.binding.clone())
        };
        let Some(term) = self.engine.terminal(t.as_str()) else { return };
        let status = term.status.as_ref().map(|s| s.state.clone());
        let fresh = {
            let inner = self.inner.lock().unwrap();
            inner.screens.get(&t).is_some_and(|o| o.status == status && o.at.elapsed() < DIALOG_EVERY)
        };
        if fresh {
            return;
        }
        let Some((rt, native)) = self.engine.locate(IdKind::Terminal, t.as_str()) else { return };
        if !rt.live || !rt.capabilities.iter().any(|k| k == AGENT_INPUT_CAPABILITY) {
            return;
        }
        let (state, begun) = self.read_screen(&t, &rt.session, &native, reader).await.unwrap_or((ScreenState::Unknown { why: "read_failed" }, WriteMark::default()));
        self.observe(&t, token.as_ref(), state, begun, status, 0);
    }

    /// The typing gate's screen check before a message, made by the
    /// delivery just before it writes (the binding is proved and the
    /// terminal's gate is held): the admission's authority on what the
    /// terminal shows. `Ok` with the read only on positive evidence that the
    /// text goes into an empty input box: the box empty with nothing over
    /// it, or Codex's queued question over an empty box. A draft, a dialog,
    /// a menu, no session, a box whose text a read without styles cannot
    /// tell from the placeholder, or a screen the reader does not recognise
    /// refuses with nothing typed, whatever the status says (a dialog the
    /// reader missed may be open, also while the agent works). On a runtime
    /// whose own input guards drafts (`agent.draft_guard`: herdr-core), an
    /// input box whose contents cannot be classified passes. No read to
    /// go by (no reader, or a backend that cannot read screens; `Ok(None)`):
    /// the status must say the agent takes input (`idle`, `done`,
    /// `working`).
    pub(super) async fn check_screen_for_prompt(&self, adm: &Admitted) -> Result<Option<ScreenState>, ApiError> {
        let status = self.engine.terminal(adm.terminal.as_str()).and_then(|t| t.status).map(|s| s.state);
        let read = match adm.reader {
            Some(reader) => match self.read_screen(&adm.terminal, &adm.session, &adm.native, reader).await {
                Ok(s) => Some(s),
                Err(e) if e.code == ApiErrorCode::CommandNotSupported => None,
                Err(e) => {
                    debug!(terminal = %adm.terminal, error = %e, "screen read before typing failed");
                    Some((ScreenState::Unknown { why: "read_failed" }, WriteMark::default()))
                }
            },
            None => None,
        };
        let Some((state, begun)) = read else {
            return match status.as_deref() {
                Some("idle" | "done" | "working") => Ok(None),
                Some("blocked") => Err(unavailable(UnavailableReason::AtTerminalPrompt, "the agent waits in a dialog in its terminal")),
                _ => Err(unavailable(UnavailableReason::StatusUnknown, "the agent's state is not known and its screen cannot be read")),
            };
        };
        self.observe(&adm.terminal, Some(&adm.token), state.clone(), begun, status, 0);
        let draft = || {
            refusal(
                ApiErrorCode::DraftConflict,
                &UnavailableReason::DraftPresent.word(),
                "the agent's input box holds a draft; sending would merge with it",
            )
        };
        let unreadable = || {
            with_diagnosis(
                unavailable(UnavailableReason::ScreenUnknown, "the agent's input box shows text a read without styles cannot tell from its placeholder; nothing was typed"),
                self.diagnosis(&adm.terminal, &adm.native),
            )
        };
        // A backend whose own input keeps a message off a person's draft
        // (`agent.draft_guard`): the input box found is enough, whatever
        // its contents.
        let draft_guard = self
            .engine
            .locate(IdKind::Terminal, adm.terminal.as_str())
            .is_some_and(|(rt, _)| rt.capabilities.iter().any(|k| k == crate::backend::AGENT_DRAFT_GUARD_CAPABILITY));
        match &state {
            ScreenState::Input { input: InputBox::Empty } => Ok(Some(state)),
            ScreenState::Input { input: InputBox::Unreadable } if draft_guard => Ok(Some(state)),
            ScreenState::Input { input: InputBox::Draft } => Err(draft()),
            ScreenState::Input { input: InputBox::Unreadable } => Err(unreadable()),
            // A queued question over the box: the box still takes a message (Codex keeps working).
            ScreenState::Dialog { dialog } if dialog.opens_with.is_some() => match dialog.input_below {
                Some(InputBox::Empty) => Ok(Some(state)),
                Some(InputBox::Draft) => Err(draft()),
                _ => Err(unreadable()),
            },
            ScreenState::Dialog { .. } => Err(unavailable(UnavailableReason::RequestPending, "the agent asks in a dialog; answer the request")),
            ScreenState::Menu { .. } => Err(unavailable(UnavailableReason::MenuOpen, "a menu is open over the agent's input box")),
            // The TUI shows no session (opencode's home after `/new`): typed
            // text would start another one.
            ScreenState::NoSession { .. } => Err(unavailable(
                UnavailableReason::SessionUnclear,
                "the agent's terminal shows no session now (a new one would start); use the terminal",
            )),
            ScreenState::Unknown { why } => {
                debug!(terminal = %adm.terminal, why, "screen not recognised before typing");
                // What it looked like, unless the read itself failed (the
                // screen kept is an earlier one then).
                let d = if *why == "read_failed" { None } else { self.diagnosis(&adm.terminal, &adm.native) };
                Err(with_diagnosis(unavailable(UnavailableReason::ScreenUnknown, "the agent's screen is not recognised; nothing was typed"), d))
            }
        }
    }

    /// The key the last screen read names for the overlay it shows
    /// (`ScreenState::Menu.dismiss`: agy's feedback survey, `0`).
    pub(super) fn dismiss_key(&self, terminal: &TerminalId) -> Option<&'static str> {
        match self.inner.lock().unwrap().screens.get(terminal).map(|o| &o.state) {
            Some(ScreenState::Menu { dismiss, .. }) => *dismiss,
            _ => None,
        }
    }

    /// A message sent anyway over an overlay with a dismiss key: the key
    /// pressed, then the screen read every [`DISMISS_EVERY`] until it shows
    /// the empty input box, at most [`DISMISS_WAIT`] (agy's survey gives
    /// it back in about 110 ms). Refused when it does not come back
    /// (`menu_open`, not to be overridden: the key was pressed and nothing
    /// else typed).
    pub(super) async fn dismiss_overlay(&self, adm: &Admitted, key: &'static str) -> Result<(), ApiError> {
        let Some(reader) = adm.reader else { return Err(unavailable(UnavailableReason::MenuOpen, "a menu is open over the agent's input box")) };
        let backend: Arc<dyn Backend> = self.engine.backend().clone();
        backend.agent_input(&adm.session, &adm.native, AgentInput::Key { key }).await?;
        let status = self.engine.terminal(adm.terminal.as_str()).and_then(|t| t.status).map(|s| s.state);
        let deadline = Instant::now() + DISMISS_WAIT;
        loop {
            tokio::time::sleep(DISMISS_EVERY).await;
            if let Ok((state, begun)) = self.read_screen(&adm.terminal, &adm.session, &adm.native, reader).await {
                let empty = state == ScreenState::Input { input: InputBox::Empty };
                self.observe(&adm.terminal, Some(&adm.token), state, begun, status.clone(), 0);
                if empty {
                    debug!(terminal = %adm.terminal, key, "overlay dismissed before a message sent anyway");
                    return Ok(());
                }
            }
            if Instant::now() >= deadline {
                info!(terminal = %adm.terminal, key, "the overlay's dismiss key gave no empty input box; the message was not typed");
                return Err(unavailable(
                    UnavailableReason::MenuOpen,
                    "the agent's overlay did not give back an empty input box after its dismiss key; the message was not typed",
                ));
            }
        }
    }

    /// What the screen last read in `native` looked like, without its text,
    /// and the agent's version as its record gives it (a `screen_unknown`
    /// refusal's `diagnosis`, 03.03 §9 "Send anyway").
    pub(super) fn diagnosis(&self, terminal: &TerminalId, native: &str) -> Option<ScreenDiagnosis> {
        let screen = self.inner.lock().unwrap().shown.get(native).cloned()?;
        let agent_version = self.with_record(terminal, |p| p.and_then(|p| p.facts().agent_version.clone()));
        Some(ScreenDiagnosis { screen_shape: scr::shape::describe(&screen), agent_version })
    }

    /// The check between a message's text, pasted on its own, and its
    /// submit key (`deliver_prompt`): the screen read again, and the key
    /// pressed only while it shows the input box (holding the text), the
    /// completion menu the text opened (a `/` command), or Codex's queued
    /// question over the box. A dialog that appeared, any other view, a
    /// screen not recognised or a failed read: the key is not pressed and
    /// the text waits in the box (`outcome_unknown`, see [`not_submitted`]).
    /// Without a reader, or on a backend that cannot read screens, the
    /// terminal's status decides: `blocked` does not take the key.
    pub(super) async fn check_before_submit(&self, adm: &Admitted) -> Result<(), ApiError> {
        let status = self.engine.terminal(adm.terminal.as_str()).and_then(|t| t.status).map(|s| s.state);
        let read = match adm.reader {
            Some(reader) => match self.read_screen(&adm.terminal, &adm.session, &adm.native, reader).await {
                Err(e) if e.code == ApiErrorCode::CommandNotSupported => None,
                Err(e) => {
                    debug!(terminal = %adm.terminal, error = %e, "screen read before the submit key failed");
                    Some((ScreenState::Unknown { why: "read_failed" }, WriteMark::default()))
                }
                Ok(s) => Some(s),
            },
            None => None,
        };
        let Some((state, begun)) = read else {
            return match status.as_deref() {
                Some("blocked") => Err(not_submitted("the agent waits in a dialog", Some(UnavailableReason::AtTerminalPrompt.word()))),
                _ => Ok(()),
            };
        };
        // Its box holds Yahui's own text: recorded as no draft (`observe`),
        // and still the input box the submit key goes to.
        self.observe(&adm.terminal, Some(&adm.token), state.clone(), begun, status, 0);
        let (why, reason) = match &state {
            ScreenState::Input { .. } | ScreenState::Menu { menu: scr::MenuKind::Slash, .. } => return Ok(()),
            ScreenState::Dialog { dialog } if dialog.opens_with.is_some() => return Ok(()),
            ScreenState::Dialog { .. } => ("a dialog opened", UnavailableReason::RequestPending),
            ScreenState::Menu { .. } => ("a menu opened", UnavailableReason::MenuOpen),
            ScreenState::NoSession { .. } => ("the terminal shows no session", UnavailableReason::SessionUnclear),
            ScreenState::Unknown { .. } => ("the screen is not recognised", UnavailableReason::ScreenUnknown),
        };
        info!(terminal = %adm.terminal, screen = state.word(), "submit key not pressed: the text stays in the input box");
        Err(not_submitted(why, Some(reason.word())))
    }

    /// The steer key's screen check (the binding check is done and the
    /// terminal's gate is held): the input box with a message the agent
    /// holds and has not sent on yet above it. Anything else refuses with
    /// nothing pressed.
    pub(super) async fn check_screen_for_steer(
        &self,
        terminal: &TerminalId,
        session: &str,
        native: &str,
        def: &'static AgentDef,
        status: Option<&str>,
        token: &BindingToken,
        want: Option<&str>,
    ) -> Result<(), ApiError> {
        let (Some(reader), Some(queue)) = (def.screen, def.queue) else {
            return Err(unavailable(UnavailableReason::NotSupported, "this agent's held messages cannot be read"));
        };
        let (state, begun) = self.read_screen(terminal, session, native, reader).await?;
        self.observe(terminal, Some(token), state.clone(), begun, status.map(str::to_owned), 0);
        // An empty box only: what a steer key does to a draft was not
        // observed (and where the program asked for no keyboard protocol,
        // ctrl+enter is Enter, which would send the draft).
        match state {
            ScreenState::Input { input: InputBox::Empty } => {}
            ScreenState::Input { .. } => {
                return Err(unavailable(UnavailableReason::DraftPresent, "the agent's input box holds a draft; nothing was pressed"))
            }
            _ => return Err(unavailable(UnavailableReason::ScreenUnknown, "the agent's input box is not shown; nothing was pressed")),
        }
        let held = {
            let inner = self.inner.lock().unwrap();
            inner.shown.get(native).map(|s| queue(s)).unwrap_or_default()
        };
        if !held.iter().any(|q| q.delivery == Delivery::Queued) {
            return Err(unavailable(UnavailableReason::NothingHeld, "the agent holds no message that waits for the end of its turn"));
        }
        // A take-back: that message among them (the gesture on an agent
        // that holds nothing recalls an earlier prompt instead).
        if let Some(w) = want {
            if !held.iter().any(|q| q.delivery == Delivery::Queued && yahui_protocol::agent::held_text_matches(&q.text, w)) {
                return Err(unavailable(UnavailableReason::NothingHeld, "the agent does not hold this message (any more)"));
            }
        }
        Ok(())
    }

    /// Takes held messages back (admitted: binding proved, gate held, the
    /// screen showed the message held over an empty box): the agent's
    /// take-back key once, then reads until the box holds text and the
    /// message has left the queue, then the clear keys, a round at a time,
    /// until the box is empty. The result lists what left the queue, in the
    /// agent's order (agy gives back every held message). After the key an
    /// error is `outcome_unknown` (the box may hold the texts).
    pub async fn take_back(&self, adm: &Admitted) -> Result<EditQueuedResult, ApiError> {
        let want = adm.edit.as_deref().expect("a take-back");
        let reader = adm.reader.expect("admitted with a screen reader");
        let queue = adm.def.queue.expect("admitted with a queue reader");
        let input = adm.def.input.expect("admitted with input");
        let held = |me: &Self| -> Vec<scr::Queued> {
            let inner = me.inner.lock().unwrap();
            inner.shown.get(&adm.native).map(|s| queue(s)).unwrap_or_default()
        };
        let before: Vec<String> = held(self).into_iter().filter(|q| q.delivery == Delivery::Queued).map(|q| q.text).collect();
        let AgentInput::Key { key } = adm.input.clone() else { unreachable!("a take-back is a key") };
        // No read records the box while it holds the taken-back text (the
        // composer stays on); the last read is recorded when it is over.
        let marked = Quiet::mark(self, &adm.terminal);
        self.key(adm, key).await?;
        let unknown = |m: &str| api(ApiErrorCode::OutcomeUnknown, m.to_owned(), Retry::Never);
        // The box fills and the message leaves the queue.
        let mut taken = None;
        for _ in 0..TAKE_BACK_READS {
            tokio::time::sleep(KEY_SETTLE).await;
            let (state, _) = self.read_screen(&adm.terminal, &adm.session, &adm.native, reader).await.map_err(|e| unknown(&e.message))?;
            let now: Vec<String> = held(self).into_iter().map(|q| q.text).collect();
            let gone: Vec<String> = before.iter().filter(|b| !now.iter().any(|n| scr::squash(n) == scr::squash(b))).cloned().collect();
            if matches!(state, ScreenState::Input { input: InputBox::Draft }) && gone.iter().any(|g| yahui_protocol::agent::held_text_matches(g, want)) {
                taken = Some(gone);
                break;
            }
        }
        let Some(taken) = taken else {
            return Err(unknown("the message did not leave the agent's queue for its input box"));
        };
        // Emptied a line at a time; the turn goes on.
        for _ in 0..CLEAR_ROUNDS {
            for k in input.clear_keys {
                self.key(adm, k).await.map_err(|e| unknown(&e.message))?;
            }
            tokio::time::sleep(KEY_SETTLE).await;
            let (state, begun) = self.read_screen(&adm.terminal, &adm.session, &adm.native, reader).await.map_err(|e| unknown(&e.message))?;
            match state {
                ScreenState::Input { input: InputBox::Empty } => {
                    drop(marked);
                    self.observe(&adm.terminal, Some(&adm.token), state, begun, None, 0);
                    return Ok(EditQueuedResult { taken });
                }
                ScreenState::Input { .. } => {}
                _ => return Err(unknown("the agent's input box is not shown any more; the taken-back text may still be in it")),
            }
        }
        Err(unknown("the agent's input box could not be emptied; the taken-back text is still in it"))
    }

    /// After typing into a working agent: read its screen again soon (a
    /// held message shows up, or moves on).
    pub fn reread_soon(&self, terminal: &TerminalId) {
        let mut inner = self.inner.lock().unwrap();
        if let Some(o) = inner.screens.get_mut(terminal) {
            o.follow_ups = 2;
            o.at = Instant::now();
        }
    }

    /// `agent.screen`: one read, classified.
    pub async fn screen(self: &Arc<Self>, p: AgentScreenParams) -> Result<AgentScreenResult, ApiError> {
        let (def, token) = {
            let inner = self.inner.lock().unwrap();
            let b = inner.bindings.get(&p.terminal_id);
            (b.map(|b| b.agent), b.and_then(|b| b.token.clone()))
        };
        let t = self
            .engine
            .terminal(p.terminal_id.as_str())
            .ok_or_else(|| api(ApiErrorCode::TargetStale, "no such terminal", Retry::AfterResync))?;
        let def = def.or_else(|| t.agent.as_ref().and_then(|a| agents::find(&a.kind)));
        let status = t.status.as_ref().map(|s| s.state.clone());
        let mut out = AgentScreenResult {
            terminal_id: p.terminal_id.clone(),
            agent: def.map(|d| d.kind.to_owned()),
            status: status.clone(),
            screen: None,
            request_id: None,
            read_ms: 0,
        };
        let Some(reader) = def.and_then(|d| d.screen) else { return Ok(out) };
        let (rt, native) = self
            .engine
            .locate(IdKind::Terminal, p.terminal_id.as_str())
            .ok_or_else(|| api(ApiErrorCode::TargetStale, "no such terminal", Retry::AfterResync))?;
        let start = Instant::now();
        let (state, begun) = self.read_screen(&p.terminal_id, &rt.session, &native, reader).await?;
        out.read_ms = start.elapsed().as_millis() as u64;
        if let (Some(d), Some(tok)) = (state.dialog(), &token) {
            out.request_id = Some(request_id(tok.as_str(), d));
        }
        out.screen = serde_json::to_value(&state).ok();
        self.observe(&p.terminal_id, token.as_ref(), state, begun, status, 0);
        Ok(out)
    }

    /// Presses one key in the terminal.
    async fn key(&self, adm: &Admitted, key: &'static str) -> Result<(), ApiError> {
        let backend: Arc<dyn Backend> = self.engine.backend().clone();
        backend.agent_input(&adm.session, &adm.native, AgentInput::Key { key }).await
    }

    /// Carries out option `i` of dialog `d` (the request, checked; the
    /// option offered) with exactly the keys its form states
    /// ([`scr::OptionAct`]), for a session's request and a launch's ask
    /// alike: a row by the arrows and the dialog's confirming key
    /// ([`Self::press_row`]), a selection by the arrows alone
    /// ([`Self::select_row`]), a key ([`Self::press_key`]), a scroll by a
    /// [`scr::ScrollWalk`] ([`Self::answer_walk`]). Whatever the screen
    /// does not confirm presses nothing more; a key that answers goes only
    /// after a read right before it ([`Self::recheck`]).
    pub(super) async fn carry_out(&self, t: &impl Answering, d: Dialog, i: usize) -> Result<AnswerResult, ApiError> {
        match d.options[i].act {
            scr::OptionAct::Row => self.press_row(t, d, i).await,
            scr::OptionAct::Select => self.select_row(t, &d, i).await,
            scr::OptionAct::Key(k) => self.press_key(t, &d, k).await,
            scr::OptionAct::Scroll { down } => {
                let walk = scr::ScrollWalk::new(&d, down);
                self.answer_walk(t, Box::new(walk), d).await
            }
        }
    }

    /// A row: the arrows to it from where the cursor is, a read until it
    /// shows the cursor there, Enter (forms: choose, then Submit) once the
    /// read right before it still shows the cursor there
    /// ([`Self::recheck`]), the dialog waited to go
    /// ([`scr::answer_steps`]).
    async fn press_row(&self, t: &impl Answering, d: Dialog, target: usize) -> Result<AnswerResult, ApiError> {
        let fp = d.fingerprint();
        let mut cur = d;
        for step in scr::answer_steps(&cur.clone(), target) {
            match step {
                AnswerStep::MoveTo(_) | AnswerStep::MoveToSubmit => {
                    let to = if let AnswerStep::MoveTo(i) = step { i } else { cur.options.len() };
                    let from = cur.selected.or(cur.on_submit.then_some(cur.options.len()));
                    let Some(from) = from else {
                        return Err(not_sent(NotSentReason::SelectionNotConfirmed, None, "the selection is not readable"));
                    };
                    for k in scr::arrows_for(&cur, from, to) {
                        // An arrow answers nothing: any failure is a refusal.
                        t.input(self, AgentInput::Key { key: k })
                            .await
                            .map_err(|_| not_sent(NotSentReason::SelectionNotConfirmed, None, "an arrow key was not delivered"))?;
                    }
                    let mut landed = None;
                    for _ in 0..4 {
                        match self.reread(t, &fp).await? {
                            Reread::Same(now) if (step == AnswerStep::MoveToSubmit && now.on_submit) || now.selected == Some(to) => {
                                landed = Some(now);
                                break;
                            }
                            Reread::Same(_) | Reread::Failed => {}
                            Reread::Gone => return Err(not_sent(NotSentReason::RequestGone, None, "the dialog went away")),
                        }
                    }
                    cur = landed.ok_or_else(|| not_sent(NotSentReason::SelectionNotConfirmed, None, "the selection did not land on the option"))?;
                }
                AnswerStep::Choose => {
                    self.recheck(t, &cur).await?;
                    t.input(self, AgentInput::Key { key: "enter" }).await?;
                    let mut chosen = None;
                    for _ in 0..4 {
                        match self.reread(t, &fp).await? {
                            Reread::Same(now) if now.chosen == Some(target) => {
                                chosen = Some(now);
                                break;
                            }
                            Reread::Same(_) | Reread::Failed => {}
                            // Enter on the option ended the form: answered.
                            Reread::Gone => return Ok(sent(true)),
                        }
                    }
                    cur = chosen.ok_or_else(|| not_sent(NotSentReason::SelectionNotConfirmed, None, "the choice did not take"))?;
                }
                AnswerStep::Submit => return self.press_key(t, &cur, "enter").await,
            }
        }
        unreachable!("answer steps end with Submit")
    }

    /// A selection (one event's other hook): the arrows to its row and no
    /// confirming key. Sent once a read shows the same view with the cursor
    /// on that row (by its label) and the view changed (that row's
    /// details): confirmed; the cursor there and the view not changed yet:
    /// not confirmed. Another view: `request_changed`; none:
    /// `request_gone`; the cursor never there: `selection_not_confirmed`.
    async fn select_row(&self, t: &impl Answering, d: &Dialog, to: usize) -> Result<AnswerResult, ApiError> {
        let Some(from) = d.selected else {
            return Err(not_sent(NotSentReason::SelectionNotConfirmed, None, "the selection is not readable"));
        };
        for k in scr::arrows_for(d, from, to) {
            t.input(self, AgentInput::Key { key: k })
                .await
                .map_err(|_| not_sent(NotSentReason::SelectionNotConfirmed, None, "an arrow key was not delivered"))?;
        }
        let fp = d.fingerprint();
        let label = scr::squash(&d.options[to].label);
        let same_view = |n: &Dialog| {
            n.kind == d.kind && scr::squash(&n.title) == scr::squash(&d.title) && n.question.as_deref().map(scr::squash) == d.question.as_deref().map(scr::squash)
        };
        let mut landed = false;
        for _ in 0..4 {
            tokio::time::sleep(KEY_SETTLE).await;
            match t.read(self).await {
                Ok(ScreenState::Dialog { dialog: n }) if same_view(&n) => {
                    if n.selected == Some(to) && n.options.get(to).is_some_and(|o| scr::squash(&o.label) == label) {
                        if n.fingerprint() != fp {
                            return Ok(sent(true));
                        }
                        landed = true;
                    }
                }
                Ok(ScreenState::Dialog { dialog: n }) => return Err(not_sent(NotSentReason::RequestChanged, Some(t.request_id(&n)), "another dialog is shown now")),
                Ok(_) => return Err(not_sent(NotSentReason::RequestGone, None, "the dialog went away")),
                Err(_) => {}
            }
        }
        if landed {
            Ok(sent(false))
        } else {
            Err(not_sent(NotSentReason::SelectionNotConfirmed, None, "the selection did not land on the option"))
        }
    }

    /// Reads the dialog again after keys ([`KEY_SETTLE`]): the same one
    /// (`fp`), none, or a read that failed; another dialog is
    /// `request_changed`.
    async fn reread(&self, t: &impl Answering, fp: &str) -> Result<Reread, ApiError> {
        tokio::time::sleep(KEY_SETTLE).await;
        Ok(match t.read(self).await {
            Ok(ScreenState::Dialog { dialog }) if dialog.fingerprint() == fp => Reread::Same(dialog),
            Ok(ScreenState::Dialog { dialog }) => return Err(not_sent(NotSentReason::RequestChanged, Some(t.request_id(&dialog)), "another dialog is shown now")),
            Ok(_) => Reread::Gone,
            Err(_) => Reread::Failed,
        })
    }

    /// The read right before a key that answers dialog `d` (as the last
    /// read showed it: the request, checked): the key may go only when it
    /// shows the same request ([`Dialog::fingerprint`]: kind, title,
    /// question, subject, option labels) with the cursor where `d` has it:
    /// on the row a row's arrows moved it to, or where the request showed
    /// it for a key option (a key can act on the row under the cursor:
    /// Codex's `t` in one event's hooks). Another dialog is
    /// `request_changed`, none `request_gone`, the cursor elsewhere
    /// `selection_not_confirmed`, no read `dialog_unreadable`: nothing is
    /// pressed.
    async fn recheck(&self, t: &impl Answering, d: &Dialog) -> Result<(), ApiError> {
        let fp = d.fingerprint();
        for _ in 0..4 {
            match self.reread(t, &fp).await? {
                Reread::Same(now) if (now.selected, now.on_submit) == (d.selected, d.on_submit) => return Ok(()),
                Reread::Same(_) => return Err(not_sent(NotSentReason::SelectionNotConfirmed, None, "the selection moved before the key; nothing was pressed")),
                Reread::Gone => return Err(not_sent(NotSentReason::RequestGone, None, "the dialog went away")),
                Reread::Failed => {}
            }
        }
        Err(not_sent(NotSentReason::DialogUnreadable, None, "the screen could not be read before the key; nothing was pressed"))
    }

    /// Answers a request by keys (admitted: binding proved, gate held).
    /// Reads the screen, checks the dialog is the request and the option is
    /// offered on it, and carries it out by its form
    /// ([`Self::carry_out`]): a row by the arrows, the selection checked,
    /// Enter (forms: choose, then Submit) and the dialog waited to go; a
    /// selection by the arrows alone; a key; a scroll. An error before the
    /// confirming key means nothing was answered; a lost confirming key is
    /// `outcome_unknown`.
    pub async fn answer(&self, adm: &Admitted) -> Result<AnswerResult, ApiError> {
        let ans = adm.answer.as_ref().expect("an answer");
        let reader = adm.reader.expect("admitted with a screen reader");
        let token = adm.token.clone();
        let t = Bound(adm);
        let (state, begun) = self
            .read_screen(&adm.terminal, &adm.session, &adm.native, reader)
            .await
            .map_err(|_| not_sent(NotSentReason::DialogUnreadable, None, "the terminal's screen could not be read"))?;
        self.observe(&adm.terminal, Some(&token), state.clone(), begun, None, 0);
        let mut d = match state {
            ScreenState::Dialog { dialog } => dialog,
            ScreenState::Unknown { .. } => return Err(not_sent(NotSentReason::DialogUnreadable, None, "the screen shows nothing Yahui can read")),
            _ => return Err(not_sent(NotSentReason::RequestGone, None, "the agent no longer asks")),
        };
        let shown = request_id(token.as_str(), &d);
        if shown != ans.request_id {
            return Err(not_sent(NotSentReason::RequestChanged, Some(shown), "the dialog on the screen is another request"));
        }
        if !d.answerable() {
            return Err(not_sent(NotSentReason::AnswerInTerminal, None, "this dialog is answered in the terminal"));
        }
        if scr::pages::answered_together(&d) {
            return self.answer_pages(adm, d).await;
        }
        if d.form.is_some() {
            return self.answer_form(adm, d).await;
        }
        // The option (or the answer's single choice for a question).
        let oid = ans
            .answers
            .first()
            .and_then(|a| a.option_ids.first())
            .map(|o| o.as_str().to_owned())
            .unwrap_or_else(|| ans.option_id.as_str().to_owned());
        if let Some(open) = d.opens_with {
            // A collapsed question (filled from the record): press the key
            // the screen names, read again, and go on only when the opened
            // dialog is that question; otherwise nothing more is pressed.
            let Some(i) = option_index(&oid).filter(|i| *i < d.options.len()) else {
                return Err(not_sent(NotSentReason::OptionGone, None, "no such option on the question"));
            };
            // "Other" takes typed text (checked before any key); a preset
            // option none.
            let paste = self
                .engine
                .locate(IdKind::Terminal, adm.terminal.as_str())
                .is_some_and(|(rt, _)| rt.capabilities.iter().any(|k| k == crate::backend::AGENT_PASTE_CAPABILITY));
            let typed = collapsed_text(d.options[i].takes_text, answer_text_of(ans), paste)?;
            self.key(adm, open).await.map_err(|_| not_sent(NotSentReason::SelectionNotConfirmed, None, "the key that opens the question was not delivered"))?;
            let mut opened = None;
            for _ in 0..6 {
                tokio::time::sleep(KEY_SETTLE).await;
                let Ok((s, begun)) = self.read_screen(&adm.terminal, &adm.session, &adm.native, reader).await else {
                    continue;
                };
                self.observe(&adm.terminal, Some(&token), s.clone(), begun, None, 0);
                if let ScreenState::Dialog { dialog } = s {
                    if dialog.opens_with.is_none() {
                        opened = Some(dialog);
                        break;
                    }
                }
            }
            let Some(o) = opened else {
                return Err(not_sent(NotSentReason::DialogUnreadable, None, "the question did not open"));
            };
            if !opened_matches(&d, &o) {
                return Err(not_sent(NotSentReason::RequestChanged, Some(request_id(token.as_str(), &o)), "the opened question is not the request"));
            }
            if let Some(text) = typed {
                // The cursor onto "Other", the paste, the row read back, Enter.
                let walk = scr::codex::OtherWalk::answer(&o, &text).map_err(|(r, m)| not_sent(r, None, m))?;
                return self.answer_walk(&t, Box::new(walk), o).await;
            }
            d = o;
        }
        // The option the request offers under that id ([`offered`]: never a
        // row shown but not offered, nor one that leaves the session); Esc
        // where the dialog's Esc is a safe cancel and it offers none of its
        // own.
        let Some((target, _)) = offered(&d).find(|(i, o)| o.id(*i) == oid) else {
            if oid == ESC_OPTION && d.esc == EscMeaning::Cancel {
                return self.press_key(&t, &d, "esc").await;
            }
            return Err(not_sent(NotSentReason::OptionGone, None, "no such option on the dialog"));
        };
        if d.options[target].takes_text || ans.text.as_deref().is_some_and(|t| !t.is_empty()) || ans.answers.iter().any(|a| a.text.is_some()) {
            return Err(not_sent(NotSentReason::TextUnsupported, None, "Yahui does not type into a dialog's text entry; answer in the terminal"));
        }
        self.carry_out(&t, d, target).await
    }

    /// Answers a question form in one action (`answer_by: questions`; `d`
    /// is the request, checked answerable): the submit option with one
    /// answer per question of the record (several choices, typed text where
    /// the request `types_text`), or the form's option that ends it
    /// without the answers ("Chat about this"). Text is checked as a
    /// prompt's is before any key ([`scr::answer_text`]). A
    /// [`scr::pages::FormWalk`] does the keys ([`Self::answer_walk`]).
    async fn answer_pages(&self, adm: &Admitted, d: Dialog) -> Result<AnswerResult, ApiError> {
        let ans = adm.answer.as_ref().expect("an answer");
        // The form read again just now, matched again with the record as it
        // is now: one open call, the same structure.
        let questions = match self.with_record(&adm.terminal, |p| p.map(|p| scr::pages::matched_call(&d, p))) {
            Some(Ok(c)) => c.questions,
            None => return Err(not_sent(NotSentReason::AnswerInTerminal, None, "the record does not hold these questions; answer in the terminal")),
            Some(Err(_)) => return Err(not_sent(NotSentReason::AnswerInTerminal, None, "the record's questions are not the dialog's; answer in the terminal")),
        };
        let pages = d.pages.clone().unwrap_or_default();
        let walk = if ans.option_id.as_str() == SUBMIT_OPTION {
            let mut answers = ans.answers.clone();
            for a in answers.iter_mut() {
                if let Some(t) = a.text.as_deref().filter(|t| !t.is_empty()) {
                    let t = scr::answer_text(t).map_err(|r| refusal(ApiErrorCode::Unknown("invalid_input".into()), &r.word(), "the answer's text cannot be typed"))?;
                    a.text = Some(t);
                }
            }
            scr::pages::FormWalk::answer(&questions, &answers, pages.types_text).map_err(|(r, m)| not_sent(r, None, m))?
        } else if pages.declines.is_some() && option_index(ans.option_id.as_str()) == pages.declines {
            if !ans.answers.is_empty() || ans.text.is_some() {
                return Err(not_sent(NotSentReason::OptionGone, None, "this option takes no answers"));
            }
            scr::pages::FormWalk::decline(&questions)
        } else {
            return Err(not_sent(NotSentReason::OptionGone, None, "these questions are answered together, with the submit option"));
        };
        self.answer_walk(&Bound(adm), Box::new(walk), d).await
    }

    /// Answers a question form of agy, Codex, opencode or omp in one action
    /// ([`scr::ask`]; `d` is the request, checked answerable): the submit
    /// option with one answer per question (the record's, else the
    /// screen's: [`scr::ask::questions`]), or omp's Esc cancel alone. Text
    /// is checked as a prompt's is before any key ([`scr::answer_text`]);
    /// an [`scr::ask::AskWalk`] does the keys ([`Self::answer_walk`]).
    async fn answer_form(&self, adm: &Admitted, d: Dialog) -> Result<AnswerResult, ApiError> {
        let ans = adm.answer.as_ref().expect("an answer");
        if ans.option_id.as_str() == ESC_OPTION && d.esc == EscMeaning::Cancel {
            if !ans.answers.is_empty() || ans.text.is_some() {
                return Err(not_sent(NotSentReason::OptionGone, None, "this option takes no answers"));
            }
            return self.press_key(&Bound(adm), &d, "esc").await;
        }
        if ans.option_id.as_str() != SUBMIT_OPTION {
            return Err(not_sent(NotSentReason::OptionGone, None, "these questions are answered together, with the submit option"));
        }
        let Some(questions) = self.with_record(&adm.terminal, |p| scr::ask::questions(&d, p)) else {
            return Err(not_sent(NotSentReason::AnswerInTerminal, None, "neither the record nor the screen gives these questions; answer in the terminal"));
        };
        if scr::ask::offer(&d, &questions).is_err() {
            return Err(not_sent(NotSentReason::AnswerInTerminal, None, "the questions are not the form's; answer in the terminal"));
        }
        let mut answers = ans.answers.clone();
        for a in answers.iter_mut() {
            if let Some(t) = a.text.as_deref().filter(|t| !t.is_empty()) {
                let t = scr::answer_text(t).map_err(|r| refusal(ApiErrorCode::Unknown("invalid_input".into()), &r.word(), "the answer's text cannot be typed"))?;
                a.text = Some(t);
            }
        }
        let walk = scr::ask::AskWalk::answer(&d, &questions, &answers).map_err(|(r, m)| not_sent(r, None, m))?;
        self.answer_walk(&Bound(adm), Box::new(walk), d).await
    }

    /// Drives a walk ([`scr::Walk`]) from the dialog `d` (the request,
    /// checked): each step's keys or paste, a read after [`KEY_SETTLE`],
    /// again until [`PAGE_WAIT`] while the screen shows what it showed
    /// before (a failed read counts as nothing new), and [`Self::press_key`]
    /// for the key that sends, the only confirming key (pressed only while
    /// a read right before it shows what the walk sent on). A lost key or
    /// paste before it is the walk's `stalled` reason (nothing sent);
    /// anything the walk does not expect presses nothing more
    /// (`answer_in_terminal`: the dialog may hold choices, never sent). A
    /// walk that ends where the screen shows what it was to reach is sent
    /// ([`scr::Move::Done`]: a scrolled list). In a session no read is
    /// recorded until the walk is over (each page would show as another
    /// request); the last read is recorded then.
    async fn answer_walk(&self, t: &impl Answering, mut walk: Box<dyn scr::Walk>, d: Dialog) -> Result<AnswerResult, ApiError> {
        let quiet = t.quiet(self);
        let mut state = ScreenState::Dialog { dialog: d };
        let mut moved = Instant::now();
        let out = loop {
            match walk.next(&state) {
                scr::Move::Keys(keys) => {
                    debug!(terminal = %t.terminal(), keys = ?keys, "answer walk: keys");
                    let mut lost = false;
                    for k in keys {
                        if t.input(self, AgentInput::Key { key: k }).await.is_err() {
                            lost = true;
                            break;
                        }
                    }
                    if lost {
                        let (r, m) = walk.stalled();
                        break Err(not_sent(r, None, m));
                    }
                    moved = Instant::now();
                }
                scr::Move::Type(text) => {
                    debug!(terminal = %t.terminal(), chars = text.chars().count(), "answer walk: paste");
                    if t.input(self, AgentInput::Paste { text }).await.is_err() {
                        let (r, m) = walk.stalled();
                        break Err(not_sent(r, None, m));
                    }
                    moved = Instant::now();
                }
                scr::Move::Again if moved.elapsed() < PAGE_WAIT => {}
                scr::Move::Again => {
                    let (r, m) = walk.stalled();
                    break Err(not_sent(r, None, m));
                }
                scr::Move::Stop(r, m) => {
                    debug!(terminal = %t.terminal(), reason = r.as_str(), screen = state.word(), "answer walk: stopped");
                    break Err(not_sent(r, None, m));
                }
                scr::Move::Submit(k) => {
                    debug!(terminal = %t.terminal(), key = k, "answer walk: sends");
                    break self.press_key(t, state.dialog().expect("the walk submits on a dialog"), k).await;
                }
                scr::Move::Done => break Ok(sent(true)),
            }
            tokio::time::sleep(KEY_SETTLE).await;
            // A failed read is read again until the step's wait is over.
            if let Ok(s) = t.read(self).await {
                state = s;
            }
        };
        if let Some(q) = quiet {
            drop(q);
            let _ = t.read(self).await;
        }
        out
    }

    /// Presses `key`, which answers dialog `d` (as the last read showed
    /// it), once the read right before it shows the same ([`Self::recheck`]),
    /// and waits ([`CONFIRM_WAIT`] at most) for the dialog to change or go:
    /// confirmed when it did. A key option, and the confirming key of a row
    /// or a walk.
    async fn press_key(&self, t: &impl Answering, d: &Dialog, key: &'static str) -> Result<AnswerResult, ApiError> {
        self.recheck(t, d).await?;
        let fp = d.fingerprint();
        t.input(self, AgentInput::Key { key }).await?;
        let deadline = Instant::now() + CONFIRM_WAIT;
        let mut gone = false;
        while Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(250)).await;
            match t.read(self).await {
                Ok(s) if s.dialog().is_some_and(|d| d.fingerprint() == fp) => {}
                Ok(_) => {
                    gone = true;
                    break;
                }
                Err(_) => continue,
            }
        }
        Ok(sent(gone))
    }
}

/// An answer sent (its last key delivered); `confirmed`: the screen showed
/// what it should make.
fn sent(confirmed: bool) -> AnswerResult {
    AnswerResult { outcome: AnswerOutcome::Sent, reason: None, current_request_id: None, confirmed: Some(confirmed) }
}

/// A read after an answer's keys ([`AgentService::reread`]).
enum Reread {
    /// The same dialog.
    Same(Dialog),
    /// No dialog.
    Gone,
    /// The read failed.
    Failed,
}

/// Where an answer's keys go and how its screen is read: a session's
/// request ([`Bound`], `request.answer`) or a launch's ask held for its
/// answer (`launch.answer`). The steps that carry an option out are the
/// same for both ([`AgentService::carry_out`]).
pub(super) trait Answering: Sync {
    fn terminal(&self) -> &TerminalId;
    /// Types one input into the terminal.
    fn input(&self, svc: &AgentService, input: AgentInput) -> impl std::future::Future<Output = Result<(), ApiError>> + Send;
    /// One read of the screen as the answer's reader reads it (a
    /// session's read is recorded, unless quiet).
    fn read(&self, svc: &AgentService) -> impl std::future::Future<Output = Result<ScreenState, ApiError>> + Send;
    /// The id of the request dialog `d` is.
    fn request_id(&self, d: &Dialog) -> RequestId;
    /// Keeps a session's reads from being recorded while a walk runs
    /// ([`Quiet`]); `None` where reads are not recorded.
    fn quiet<'s>(&self, svc: &'s AgentService) -> Option<Quiet<'s>>;
}

/// A session's request answered (`request.answer`, admitted): keys into
/// the agent's terminal, reads recorded with the binding's token.
pub(super) struct Bound<'a>(pub(super) &'a Admitted);

impl Answering for Bound<'_> {
    fn terminal(&self) -> &TerminalId {
        &self.0.terminal
    }

    async fn input(&self, svc: &AgentService, input: AgentInput) -> Result<(), ApiError> {
        let backend: Arc<dyn Backend> = svc.engine.backend().clone();
        backend.agent_input(&self.0.session, &self.0.native, input).await
    }

    async fn read(&self, svc: &AgentService) -> Result<ScreenState, ApiError> {
        let a = self.0;
        let (state, begun) = svc.read_screen(&a.terminal, &a.session, &a.native, a.reader.expect("admitted with a screen reader")).await?;
        svc.observe(&a.terminal, Some(&a.token), state.clone(), begun, None, 0);
        Ok(state)
    }

    fn request_id(&self, d: &Dialog) -> RequestId {
        request_id(self.0.token.as_str(), d)
    }

    fn quiet<'s>(&self, svc: &'s AgentService) -> Option<Quiet<'s>> {
        Some(Quiet::mark(svc, &self.0.terminal))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn obs(state: ScreenState, status: &str, ago: Duration) -> ScreenObs {
        ScreenObs { state, status: Some(status.into()), at: Instant::now() - ago, record_rev: 1, follow_ups: 0, request: None }
    }
    const DRAFT: ScreenState = ScreenState::Input { input: InputBox::Draft };
    const EMPTY: ScreenState = ScreenState::Input { input: InputBox::Empty };

    #[test]
    fn a_draft_is_read_again_until_it_is_gone() {
        // Nothing else changes when the draft is deleted in the terminal.
        assert!(!due(Some(&obs(DRAFT, "done", Duration::from_millis(100))), Some("done"), 1, false));
        assert!(due(Some(&obs(DRAFT, "done", DIALOG_EVERY)), Some("done"), 1, false));
        assert!(due(Some(&obs(DRAFT, "idle", DIALOG_EVERY)), Some("idle"), 1, false));
    }

    /// A Codex 0.172 record: an asynchronous question call (two questions
    /// when `two`) in the running turn, unanswered.
    fn async_record(two: bool) -> (tempfile::TempDir, yahui_agents::Follower) {
        use serde_json::json;
        let ts = "2026-01-01T00:00:00.000Z";
        let r = |t: &str, p: serde_json::Value| json!({"timestamp": ts, "type": t, "payload": p}).to_string();
        let qs = if two {
            r#"[{"title":"Which color?","options":["Red","Green"]},{"title":"Any title?"}]"#
        } else {
            r#"[{"title":"Which color?","options":["Red","Green"]}]"#
        };
        let args = format!(r#"{{"questions":{qs}}}"#);
        let lines = [
            r(
                "session_meta",
                json!({"id":"0199a0a0-0000-7000-8000-000000000004","timestamp":ts,"cwd":"/w","originator":"codex_cli_rs","cli_version":"0.172.0","source":"cli"}),
            ),
            r("event_msg", json!({"type":"task_started","turn_id":"t1"})),
            r("event_msg", json!({"type":"item_completed","turn_id":"t1","item":{"type":"UserMessage","id":"u1","content":[{"type":"text","text":"ask"}]}})),
            r("response_item", json!({"type":"function_call","name":"request_user_input_async","arguments":args,"call_id":"call_9"})),
            r("response_item", json!({"type":"function_call_output","call_id":"call_9","output":"{\"accepted\":true}"})),
        ];
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rollout-2026-01-01T00-00-00-0199a0a0-0000-7000-8000-000000000004.jsonl");
        std::fs::write(&path, lines.join("\n") + "\n").unwrap();
        let f = yahui_agents::read_all(&path, yahui_agents::codex::factory).unwrap();
        (dir, f)
    }

    fn collapsed(n: u32) -> Dialog {
        let raw = format!(
            "• Queued follow-up inputs\n  ? {n} question{}\n    ⇧← to answer\n\n\n› \x1b[2mAsk Codex to do anything\x1b[22m\n\n  GPT-6-Luna low · ~/w\n  ← for agents · ? for shortcuts\n",
            if n == 1 { "" } else { "s" }
        );
        match scr::codex::read(&scr::Screen::from_ansi(&raw)) {
            ScreenState::Dialog { dialog } => dialog,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_collapsed_question_is_filled_from_the_record() {
        let (_d, f) = async_record(false);
        let mut d = collapsed(1);
        assert!(is_collapsed(&d));
        let before = d.fingerprint();
        fill_collapsed(&mut d, Some(f.projection()));
        assert_eq!(d.question.as_deref(), Some("Which color?"));
        // Codex's "Other" last, as the opened editor shows it: a typed answer.
        assert_eq!(d.options.iter().map(|o| o.label.as_str()).collect::<Vec<_>>(), ["Red", "Green", "Other"]);
        assert_eq!(d.options.iter().map(|o| o.takes_text).collect::<Vec<_>>(), [false, false, true]);
        assert!(d.answerable());
        // Another question: another request.
        assert_ne!(d.fingerprint(), before);
        let req = request_of(RequestId::from("rq_1"), "now", &d, Some(f.projection()));
        assert_eq!(req.kind, RequestKind::Question);
        assert_eq!(req.unavailable, None);
        assert_eq!(req.questions.len(), 1);
        assert_eq!(req.questions[0].text, "Which color?");
        assert_eq!(req.options.iter().map(|o| o.id.as_str()).collect::<Vec<_>>(), ["o1", "o2", "o3"]);
        assert_eq!(req.options[2].takes_text, Some(true));
        assert_eq!(req.questions[0].allows_text, Some(true));
        assert_eq!(req.tool_call.as_ref().map(|i| i.as_str()), Some("t:call_9"));
        // The opened editor is that question when its text and options are
        // the same ("Other" last in both); anything else is not.
        let open = |q: &str, opts: &[&str]| Dialog {
            question: Some(q.into()),
            options: opts
                .iter()
                .map(|l| scr::ShownOption { label: (*l).into(), digit: None, key: None, description: None, takes_text: *l == "Other", ends_agent: false, ..Default::default() })
                .collect(),
            selected: Some(0),
            opens_with: None,
            input_below: None,
            pages: None,
            form: None,
            progress: None,
            esc: EscMeaning::Back,
            ..d.clone()
        };
        assert!(opened_matches(&d, &open("Which color?", &["Red", "Green", "Other"])));
        assert!(!opened_matches(&d, &open("Which colour?", &["Red", "Green", "Other"])));
        assert!(!opened_matches(&d, &open("Which color?", &["Green", "Red", "Other"])));
        assert!(!opened_matches(&d, &open("Which color?", &["Red", "Green"])));
        assert!(!opened_matches(&d, &open("Which color?", &["Red", "Green", "Blue"])));
    }

    /// Codex 0.175's editor with text in "Other" (typed in the terminal,
    /// kept when it was collapsed): still "Other", the text its description.
    fn opened_with_other(held: &str) -> Dialog {
        let raw = format!("• Queued follow-up inputs\n\n\n  Which color?\n\n    1. Red\n    2. Green\n  › 3. {held}\n\n  enter submit   ⌃] skip   ⇧→ main prompt\n");
        match scr::codex::read(&scr::Screen::from_text(&raw)) {
            ScreenState::Dialog { dialog } => dialog,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_collapsed_questions_other_takes_text_typed_from_yahui() {
        let (_d, f) = async_record(false);
        let mut d = collapsed(1);
        fill_collapsed(&mut d, Some(f.projection()));
        // The card takes the text for "Other" (03.03 §9: `types_text`).
        let req = request_of(RequestId::from("rq_1"), "now", &d, Some(f.projection()));
        assert_eq!((req.types_text, req.options[2].takes_text), (Some(true), Some(true)));
        // Several collapsed questions are answered in the terminal: no text.
        let (_d2, f2) = async_record(true);
        let mut two = collapsed(2);
        fill_collapsed(&mut two, Some(f2.projection()));
        assert_eq!(request_of(RequestId::from("rq_2"), "now", &two, Some(f2.projection())).types_text, None);
        // The opened editor is the question whatever "Other" holds; what it
        // holds is read, so the walk refuses to paste over it.
        let opened = opened_with_other("aux");
        assert!(opened_matches(&d, &opened));
        assert_eq!((opened.options[2].label.as_str(), opened.options[2].description.as_deref()), ("Other", Some("aux")));
        assert!(opened_matches(&d, &opened_with_other("Other")));
        // Checked before any key.
        let word = |r: Result<Option<String>, ApiError>| r.err().and_then(|e| e.details.and_then(|d| d.get("reason").and_then(|v| v.as_str().map(str::to_owned))));
        assert_eq!(collapsed_text(true, Some("harbor café #7"), true).unwrap(), Some("harbor café #7".to_owned()));
        assert_eq!(collapsed_text(false, None, true).unwrap(), None);
        assert_eq!(word(collapsed_text(false, Some("x"), true)).as_deref(), Some("text_unsupported"));
        assert_eq!(word(collapsed_text(true, None, true)).as_deref(), Some("option_gone"));
        assert_eq!(word(collapsed_text(true, Some("x"), false)).as_deref(), Some("text_unsupported"));
        assert_eq!(word(collapsed_text(true, Some("a\nb"), true)).as_deref(), Some("text_unsupported"));
        assert_eq!(word(collapsed_text(true, Some("a\tb"), true)).as_deref(), Some("text_unsupported"));
        assert!(collapsed_text(true, Some("a\u{7}b"), true).is_err());
    }

    /// A Codex 0.172 record with the given async question calls in the
    /// running turn (each `(call id, questions JSON)`), and the answers
    /// recorded (reply messages for `(call id, index, question, answer)`).
    fn async_calls(calls: &[(&str, &str)], answered: &[(&str, usize, &str, &str)]) -> (tempfile::TempDir, yahui_agents::Follower) {
        use serde_json::json;
        let ts = "2026-01-01T00:00:00.000Z";
        let r = |t: &str, p: serde_json::Value| json!({"timestamp": ts, "type": t, "payload": p}).to_string();
        let mut lines = vec![
            r(
                "session_meta",
                json!({"id":"0199a0a0-0000-7000-8000-000000000004","timestamp":ts,"cwd":"/w","originator":"codex_cli_rs","cli_version":"0.172.0","source":"cli"}),
            ),
            r("event_msg", json!({"type":"task_started","turn_id":"t1"})),
            r("event_msg", json!({"type":"item_completed","turn_id":"t1","item":{"type":"UserMessage","id":"u1","content":[{"type":"text","text":"ask"}]}})),
        ];
        for (id, qs) in calls {
            lines.push(r("response_item", json!({"type":"function_call","name":"request_user_input_async","arguments":format!(r#"{{"questions":{qs}}}"#),"call_id":id})));
            lines.push(r("response_item", json!({"type":"function_call_output","call_id":id,"output":"{\"accepted\":true}"})));
        }
        for (k, (id, i, q, a)) in answered.iter().enumerate() {
            let item = serde_json::to_string(&json!(["request_user_input_async", id, i])).unwrap();
            let body = json!([{"answer": a, "question": q, "questionItemId": item}]).to_string();
            let text = format!("<send_user_message_question_reply>\n{body}\n</send_user_message_question_reply>");
            lines.push(r("event_msg", json!({"type":"item_completed","turn_id":"t1","item":{"type":"UserMessage","id":format!("u{}", k + 2),"content":[{"type":"text","text":text}]}})));
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rollout-2026-01-01T00-00-00-0199a0a0-0000-7000-8000-000000000004.jsonl");
        std::fs::write(&path, lines.join("\n") + "\n").unwrap();
        let f = yahui_agents::read_all(&path, yahui_agents::codex::factory).unwrap();
        (dir, f)
    }

    #[test]
    fn a_collapsed_question_is_the_last_the_record_holds() {
        let first = r#"[{"title":"Which color?","options":["Red","Green"]}]"#;
        let second = r#"[{"title":"Which size?","options":["Small","Large"]}]"#;
        // The first one skipped in the terminal (nothing recorded) or its
        // answer still queued: Codex holds one, the record two pending.
        let (_d, f) = async_calls(&[("call_1", first), ("call_2", second)], &[]);
        assert_eq!(pending_async(f.projection()).len(), 2);
        let mut d = collapsed(1);
        fill_collapsed(&mut d, Some(f.projection()));
        assert_eq!(d.question.as_deref(), Some("Which size?"));
        assert!(d.answerable());
        // Answered earlier in the turn: not pending, the next one is shown.
        let (_d, f) = async_calls(&[("call_1", first), ("call_2", second)], &[("call_1", 0, "Which color?", "Red")]);
        assert_eq!(pending_async(f.projection()).len(), 1);
        let mut d = collapsed(1);
        fill_collapsed(&mut d, Some(f.projection()));
        assert_eq!((d.question.as_deref(), d.answer_in_terminal), (Some("Which size?"), None));
        // The same question asked twice: two questions, two pending.
        let (_d, f) = async_calls(&[("call_1", first), ("call_2", first)], &[]);
        let mut d = collapsed(2);
        fill_collapsed(&mut d, Some(f.projection()));
        assert_eq!((d.question.as_deref(), d.answer_in_terminal), (Some("Which color?"), Some("multiple_questions")));
        let req = request_of(RequestId::from("rq_3"), "now", &d, Some(f.projection()));
        assert_eq!(req.questions.len(), 2);
        // Three pending in the record, two on the screen: the last two.
        let (_d, f) = async_calls(&[("call_1", first), ("call_2", second), ("call_3", first)], &[]);
        let mut d = collapsed(2);
        fill_collapsed(&mut d, Some(f.projection()));
        let req = request_of(RequestId::from("rq_4"), "now", &d, Some(f.projection()));
        assert_eq!(req.questions.iter().map(|q| q.text.as_str()).collect::<Vec<_>>(), ["Which size?", "Which color?"]);
    }

    /// Seen live with Codex 0.172: a call whose arguments did not parse asked nothing,
    /// and an ended turn's questions are gone from Codex (the panel goes with the turn), so a new
    /// panel drawn before the new turn's first record line is not filled with the old question.
    #[test]
    fn a_collapsed_question_skips_refused_calls_and_ended_turns() {
        use serde_json::json;
        let ts = "2026-01-01T00:00:00.000Z";
        let r = |t: &str, p: serde_json::Value| json!({"timestamp": ts, "type": t, "payload": p}).to_string();
        let q = |title: &str| format!(r#"{{"questions":[{{"title":"{title}","options":["A","B"]}}]}}"#);
        let mut lines = vec![
            r(
                "session_meta",
                json!({"id":"0199a0a0-0000-7000-8000-000000000005","timestamp":ts,"cwd":"/w","originator":"codex_cli_rs","cli_version":"0.172.0","source":"cli"}),
            ),
            r("event_msg", json!({"type":"task_started","turn_id":"t1"})),
            r("event_msg", json!({"type":"item_completed","turn_id":"t1","item":{"type":"UserMessage","id":"u1","content":[{"type":"text","text":"ask"}]}})),
            r("response_item", json!({"type":"function_call","name":"request_user_input_async","arguments":q("Refused?"),"call_id":"call_1"})),
            r("response_item", json!({"type":"function_call_output","call_id":"call_1","output":"failed to parse function arguments: unknown field `question`, expected `title` or `options` at line 1 column 76"})),
            r("response_item", json!({"type":"function_call","name":"request_user_input_async","arguments":q("Asked?"),"call_id":"call_2"})),
            r("response_item", json!({"type":"function_call_output","call_id":"call_2","output":"{\"accepted\":true}"})),
        ];
        let read = |lines: &[String]| {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("rollout-2026-01-01T00-00-00-0199a0a0-0000-7000-8000-000000000005.jsonl");
            std::fs::write(&path, lines.join("\n") + "\n").unwrap();
            (dir, yahui_agents::read_all(&path, yahui_agents::codex::factory).unwrap())
        };
        let (_d, f) = read(&lines);
        let p = pending_async(f.projection());
        assert_eq!(p.iter().map(|(_, q)| q.text.as_str()).collect::<Vec<_>>(), ["Asked?"]);
        // A shell started after the question (still running): the card is about the question's call.
        lines.push(r("response_item", json!({"type":"function_call","name":"exec_command","arguments":"{\"cmd\":\"sleep 90\"}","call_id":"call_3"})));
        let (_d, f) = read(&lines);
        let mut d = collapsed(1);
        fill_collapsed(&mut d, Some(f.projection()));
        let req = request_of(RequestId::from("rq_5"), "now", &d, Some(f.projection()));
        assert_eq!(req.tool_call.as_ref().map(|i| i.as_str()), Some("t:call_2"));
        // The turn ends with the question unanswered: nothing pending any more.
        lines.push(r("event_msg", json!({"type":"task_complete","turn_id":"t1","last_agent_message":"done"})));
        let (_d, f) = read(&lines);
        assert!(pending_async(f.projection()).is_empty());
        let mut d = collapsed(1);
        fill_collapsed(&mut d, Some(f.projection()));
        assert_eq!((d.question.as_deref(), d.answer_in_terminal), (None, Some("question_not_in_record")));
    }

    #[test]
    fn a_collapsed_question_is_filled_once_the_record_catches_up() {
        // Read before the record line is written: not filled, still a card.
        let mut d = collapsed(1);
        fill_collapsed(&mut d, None);
        assert_eq!(d.answer_in_terminal, Some("question_not_in_record"));
        // A dialog shown keeps the terminal read every DIALOG_EVERY (whatever
        // the status): the next read fills it.
        assert!(due(Some(&obs(ScreenState::Dialog { dialog: d }, "blocked", DIALOG_EVERY)), Some("blocked"), 1, false));
        let mut d = collapsed(1);
        assert!(due(Some(&obs(ScreenState::Dialog { dialog: d.clone() }, "working", DIALOG_EVERY)), Some("working"), 1, false));
        let (_d, f) = async_record(false);
        fill_collapsed(&mut d, Some(f.projection()));
        assert!(d.answerable());
    }

    #[test]
    fn a_collapsed_question_the_record_does_not_match_is_answered_in_the_terminal() {
        // The screen counts two, the record has one.
        let (_d, f) = async_record(false);
        let mut d = collapsed(2);
        fill_collapsed(&mut d, Some(f.projection()));
        assert_eq!(d.question, None);
        assert!(!d.answerable());
        // No record at all.
        let mut d = collapsed(1);
        fill_collapsed(&mut d, None);
        assert_eq!(d.answer_in_terminal, Some("question_not_in_record"));
        let req = request_of(RequestId::from("rq_1"), "now", &d, None);
        assert_eq!(req.unavailable, Some(UnavailableReason::AnswerInTerminal));
        // Two in both: a card with both questions, answered in the terminal.
        let (_d, f) = async_record(true);
        let mut d = collapsed(2);
        fill_collapsed(&mut d, Some(f.projection()));
        let req = request_of(RequestId::from("rq_2"), "now", &d, Some(f.projection()));
        assert_eq!(req.questions.iter().map(|q| q.text.as_str()).collect::<Vec<_>>(), ["Which color?", "Any title?"]);
        assert_eq!(req.unavailable, Some(UnavailableReason::AnswerInTerminal));
        assert_eq!(req.unavailable_detail.as_deref(), Some("multiple_questions"));
    }

    /// A Claude Code record whose last call asks two questions (Test Run's
    /// `claude` point `ask2`), unanswered.
    fn tabbed_record() -> (tempfile::TempDir, yahui_agents::Follower) {
        use serde_json::json;
        let ts = "2026-01-01T00:00:00.000Z";
        let q = |text: &str, header: &str, opts: [(&str, &str); 2]| {
            json!({"question": text, "header": header, "multiSelect": false,
                   "options": opts.iter().map(|(l, d)| json!({"label": l, "description": d})).collect::<Vec<_>>()})
        };
        let lines = [
            json!({"type": "user", "uuid": "u1", "sessionId": "s1", "timestamp": ts, "cwd": "/w",
                   "message": {"role": "user", "content": "Add a --verbose flag to the demo CLI"}}),
            json!({"type": "assistant", "uuid": "a1", "parentUuid": "u1", "sessionId": "s1", "timestamp": ts, "requestId": "req-1",
                   "message": {"id": "msg-1", "model": "model-x", "role": "assistant", "stop_reason": "tool_use", "content": [
                       {"type": "tool_use", "id": "toolu_ask2", "name": "AskUserQuestion", "input": {"questions": [
                           q("Where should verbose output go?", "Output", [("stderr", "Keeps stdout clean for pipes"), ("stdout", "Mixed with the normal output")]),
                           q("Should -v repeat for more detail?", "Levels", [("No, one level", "Only -v"), ("Yes, -vv adds debug output", "-v for steps, -vv for debug output")]),
                       ]}}]}}),
        ];
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("0199a0a0-0000-7000-8000-00000000000c.jsonl");
        std::fs::write(&path, lines.iter().map(|l| l.to_string()).collect::<Vec<_>>().join("\n") + "\n").unwrap();
        let f = yahui_agents::read_all(&path, yahui_agents::claude::factory).unwrap();
        (dir, f)
    }

    fn tabbed_screen(name: &str) -> Dialog {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../yahui-testrun/data/screens/claude").join(format!("{name}.txt"));
        match scr::claude::read(&scr::Screen::from_text(&std::fs::read_to_string(p).unwrap())) {
            ScreenState::Dialog { dialog } => dialog,
            other => panic!("{other:?}"),
        }
    }

    /// Claude Code's questions on tabs, at their start: one request for all
    /// of them, from the record, answered with one answer per question.
    #[test]
    fn tabbed_questions_are_one_request_answered_per_question() {
        let (_d, f) = tabbed_record();
        let mut d = tabbed_screen("ask2-1");
        check_pages(&mut d, Some(f.projection()));
        assert_eq!(d.answer_in_terminal, None);
        let req = request_of(RequestId::from("rq_1"), "now", &d, Some(f.projection()));
        assert_eq!((req.kind.clone(), req.unavailable.clone(), req.answer_by.clone()), (RequestKind::Question, None, Some(AnswerBy::Questions)));
        assert_eq!(req.questions.iter().map(|q| (q.id.as_str(), q.header.as_deref())).collect::<Vec<_>>(), [("q0", Some("Output")), ("q1", Some("Levels"))]);
        assert_eq!(req.questions[1].options.iter().map(|o| o.id.as_str()).collect::<Vec<_>>(), ["q1o0", "q1o1"]);
        // "Chat about this" beside the submit option: it ends the form.
        let options: Vec<(&str, OptionKind, &str)> = req.options.iter().map(|o| (o.id.as_str(), o.kind.clone(), o.label.as_str())).collect();
        assert_eq!(options, [("submit", OptionKind::Submit, "Submit"), ("o4", OptionKind::Decline, "Chat about this")]);
        assert!(req.options.iter().all(|o| o.takes_text.is_none()));
        // The write-in rows take typed text, unless the runtime cannot paste
        // (`read_screen` clears it).
        assert_eq!(req.types_text, Some(true));
        let mut no_paste = d.clone();
        no_paste.pages.as_mut().unwrap().types_text = false;
        assert_eq!(request_of(RequestId::from("rq_1"), "now", &no_paste, Some(f.projection())).types_text, None);
        assert!(req.tool_call.is_some());
        // Answered in part in the terminal: the same request, the walk goes
        // back to the first question.
        let mut d = tabbed_screen("ask2b-1");
        check_pages(&mut d, Some(f.projection()));
        assert_eq!(d.answer_in_terminal, None);
        let req = request_of(RequestId::from("rq_2"), "now", &d, Some(f.projection()));
        assert_eq!((req.unavailable, req.answer_by), (None, Some(AnswerBy::Questions)));
        assert_eq!(req.options.len(), 2);
        // No record (yet): its questions are not known.
        let mut d = tabbed_screen("ask2-1");
        check_pages(&mut d, None);
        assert_eq!(d.answer_in_terminal, Some("question_not_in_record"));
        let req = request_of(RequestId::from("rq_3"), "now", &d, None);
        assert_eq!((req.unavailable, req.answer_by), (Some(UnavailableReason::AnswerInTerminal), None));
    }

    /// The long question (its rows drawn after a `│` rail).
    const LONG: &str = "Which parts of the storage layer should the first migration pass cover, given that the index files and the log segments are written by different services, the log segments are much larger than the index files, and the writer keeps appending to the newest segment while older ones move to the new layout?";

    /// The record of Claude Code's three-question form whose first question
    /// is [`LONG`], asked by a call (`toolu_ask4`) followed by 45 more calls
    /// in the turn; `upto`: only its first records (the prompt alone: 1).
    fn long_form_record(upto: usize) -> (tempfile::TempDir, yahui_agents::Follower) {
        use serde_json::json;
        let ts = "2026-01-01T00:00:00.000Z";
        let long = LONG;
        let pipe = "Should the filter keep the shell form a | b, or the drawn form a │ b, when the rule spans more than one line and the rail at the start of a row looks like the operator?";
        let q = |text: &str, header: &str, multi: bool, opts: &[(&str, &str)]| {
            json!({"question": text, "header": header, "multiSelect": multi,
                   "options": opts.iter().map(|(l, d)| json!({"label": l, "description": d})).collect::<Vec<_>>()})
        };
        let rec = |uuid: &str, parent: Option<&str>, extra: serde_json::Value| {
            let mut v = json!({"uuid": uuid, "parentUuid": parent, "sessionId": "s1", "timestamp": ts, "cwd": "/w"});
            for (k, x) in extra.as_object().unwrap() {
                v[k] = x.clone();
            }
            v
        };
        let mut lines = vec![
            rec("u1", None, json!({"type": "user", "message": {"role": "user", "content": "Plan the storage migration with me."}})),
            rec("a0", Some("u1"), json!({"type": "assistant", "message": {"id": "m1", "model": "model-x", "role": "assistant", "stop_reason": "tool_use", "content": [
                {"type": "tool_use", "id": "toolu_ask4", "name": "AskUserQuestion", "input": {"questions": [
                    q(long, "Scope", false, &[("Index files", "Small, written by the indexer"), ("Log segments", "Large, written by the writer")]),
                    q(pipe, "Syntax", false, &[("Shell form", "a | b"), ("Drawn form", "a │ b")]),
                    q("Which tests should run before the switch?", "Tests", true, &[("Unit", "Fast"), ("Smoke", "One run of each command"), ("End to end", "Slow")]),
                ]}}]}})),
        ];
        let mut parent = "a0".to_owned();
        for k in 0..45 {
            let (c, r, id) = (format!("c{k}"), format!("r{k}"), format!("toolu_read{k}"));
            lines.push(rec(&c, Some(&parent), json!({"type": "assistant", "message": {"id": "m1", "model": "model-x", "role": "assistant", "stop_reason": "tool_use", "content": [
                {"type": "tool_use", "id": id, "name": "Read", "input": {"file_path": format!("/w/part{k}.rs")}}]}})));
            lines.push(rec(&r, Some(&c), json!({"type": "user", "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": id, "content": "fn main() {}"}]}})));
            parent = r;
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("0199a0a0-0000-7000-8000-00000000004a.jsonl");
        std::fs::write(&path, lines.iter().take(upto).map(|l| l.to_string()).collect::<Vec<_>>().join("\n") + "\n").unwrap();
        let f = yahui_agents::read_all(&path, yahui_agents::claude::factory).unwrap();
        (dir, f)
    }

    /// The bordered form's first page as Claude Code's reader reads it.
    fn long_form_screen() -> Dialog {
        let screen = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../yahui-agents/tests/fixtures/screens/claude/ask-long-bordered.txt");
        match scr::claude::read(&scr::Screen::from_text(&std::fs::read_to_string(screen).unwrap())) {
            ScreenState::Dialog { dialog } => dialog,
            other => panic!("{other:?}"),
        }
    }

    /// Claude Code's three-question form whose first question is long (its
    /// rows drawn after a `│` rail), asked by a call more than 40
    /// records back in the turn: one request, from that call.
    #[test]
    fn a_long_question_asked_long_ago_is_one_request_from_its_call() {
        let long = LONG;
        let (_dir, f) = long_form_record(usize::MAX);
        let mut d = long_form_screen();
        check_pages(&mut d, Some(f.projection()));
        assert_eq!(d.answer_in_terminal, None);
        let req = request_of(RequestId::from("rq_1"), "now", &d, Some(f.projection()));
        assert_eq!((req.unavailable, req.answer_by), (None, Some(AnswerBy::Questions)));
        assert_eq!(req.questions[0].text, long);
        assert_eq!(req.questions.iter().map(|q| q.header.as_deref().unwrap()).collect::<Vec<_>>(), ["Scope", "Syntax", "Tests"]);
        assert_eq!(req.questions[2].multi_select, Some(true));
        assert_eq!(req.questions[0].options[1].description.as_deref(), Some("Large, written by the writer"));
        // The request is about the question's own call, not the latest one.
        let item = req.tool_call.expect("the call");
        let call = f.projection().item(&item).unwrap();
        assert!(matches!(&call.body, ItemBody::ToolCall(t) if t.call_id == "toolu_ask4"), "{call:?}");
    }

    /// A form read before the record had its call (a new watch reads the
    /// screen first) is checked again once the record is read: answerable
    /// without another screen read. Before: `question_not_in_record` until
    /// the next read of the screen.
    #[test]
    fn a_form_read_before_its_call_is_checked_again_with_the_record() {
        let (_before, early) = long_form_record(1);
        let (_after, f) = long_form_record(usize::MAX);
        let mut d = long_form_screen();
        check_pages(&mut d, Some(early.projection()));
        assert_eq!(d.answer_in_terminal, Some("question_not_in_record"));
        let mut state = ScreenState::Dialog { dialog: d };
        // The record still without the call: still in the terminal.
        recheck(&mut state, Some(early.projection()));
        recheck(&mut state, None);
        assert_eq!(state.dialog().unwrap().answer_in_terminal, Some("question_not_in_record"));
        recheck(&mut state, Some(f.projection()));
        let d = state.dialog().unwrap();
        assert_eq!(d.answer_in_terminal, None);
        let req = request_of(RequestId::from("rq_1"), "now", d, Some(f.projection()));
        assert_eq!((req.unavailable, req.answer_by), (None, Some(AnswerBy::Questions)));
        // Another reason the form is answered in the terminal stays.
        let mut d = long_form_screen();
        d.answer_in_terminal = Some("selection_unreadable");
        let mut state = ScreenState::Dialog { dialog: d };
        recheck(&mut state, Some(f.projection()));
        assert_eq!(state.dialog().unwrap().answer_in_terminal, Some("selection_unreadable"));
    }

    /// A Claude Code record whose running turn holds the AskUserQuestion
    /// calls `calls` (each its questions as the call writes them), the
    /// ones named in `answered` with their results (hand-written).
    fn claude_asks(calls: &[serde_json::Value], answered: &[usize]) -> (tempfile::TempDir, yahui_agents::Follower) {
        use serde_json::json;
        let ts = "2026-01-01T00:00:00.000Z";
        let mut lines = vec![json!({"type": "user", "uuid": "u1", "sessionId": "s1", "timestamp": ts, "cwd": "/w",
                                    "message": {"role": "user", "content": "Ask me"}})];
        let content: Vec<serde_json::Value> =
            calls.iter().enumerate().map(|(k, qs)| json!({"type": "tool_use", "id": format!("toolu_{k}"), "name": "AskUserQuestion", "input": {"questions": qs}})).collect();
        lines.push(json!({"type": "assistant", "uuid": "a1", "parentUuid": "u1", "sessionId": "s1", "timestamp": ts, "requestId": "req-1",
                          "message": {"id": "msg-1", "model": "model-x", "role": "assistant", "stop_reason": "tool_use", "content": content}}));
        for k in answered {
            lines.push(json!({"type": "user", "uuid": format!("r{k}"), "parentUuid": "a1", "sessionId": "s1", "timestamp": ts,
                              "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": format!("toolu_{k}"), "content": "answered"}]}}));
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("0199a0a0-0000-7000-8000-0000000000a5.jsonl");
        std::fs::write(&path, lines.iter().map(|l| l.to_string()).collect::<Vec<_>>().join("\n") + "\n").unwrap();
        let f = yahui_agents::read_all(&path, yahui_agents::claude::factory).unwrap();
        (dir, f)
    }

    fn question(text: &str, labels: &[&str]) -> serde_json::Value {
        serde_json::json!({"question": text, "header": "H", "multiSelect": false,
                           "options": labels.iter().map(|l| serde_json::json!({"label": l, "description": "d"})).collect::<Vec<_>>()})
    }

    /// The question only the record shows (03.03 §6) is the one open
    /// question call of the turn, answered in the terminal: one question's
    /// options are the request's, several questions keep theirs; the id
    /// follows the binding and the call. None for no open call, two, or a
    /// question without options.
    #[test]
    fn a_question_only_the_record_shows_is_its_one_open_call() {
        let one = serde_json::json!([question("Which colour?", &["Red", "Green"])]);
        let (_d, f) = claude_asks(std::slice::from_ref(&one), &[]);
        let req = record_question("b_1", f.projection()).expect("a question");
        assert_eq!((req.kind.clone(), req.unavailable, req.unavailable_detail.as_deref()), (RequestKind::Question, Some(UnavailableReason::AnswerInTerminal), Some("unknown_dialog")));
        assert_eq!((req.answer_by.clone(), req.types_text, req.blocking, req.title.clone(), req.message.clone()), (None, None, Some(true), None, None));
        assert_eq!(req.questions.len(), 1);
        assert_eq!(req.options.iter().map(|o| (o.id.as_str(), o.label.as_str(), o.kind.clone())).collect::<Vec<_>>(), [("q0o0", "Red", OptionKind::Submit), ("q0o1", "Green", OptionKind::Submit)]);
        let call = f.projection().item(req.tool_call.as_ref().expect("its call")).unwrap();
        assert!(matches!(&call.body, ItemBody::ToolCall(t) if t.call_id == "toolu_0"), "{call:?}");
        assert_eq!(req.created_at, call.created_at);
        assert_eq!(record_question("b_1", f.projection()).unwrap().id, req.id, "the same while the call is open");
        assert_ne!(record_question("b_2", f.projection()).unwrap().id, req.id, "another binding, another id");

        let two = serde_json::json!([question("Which colour?", &["Red", "Green"]), question("Which size?", &["Small", "Large"])]);
        let (_d, f) = claude_asks(std::slice::from_ref(&two), &[]);
        let req = record_question("b_1", f.projection()).expect("a question");
        assert_eq!(req.questions.iter().map(|q| q.text.as_str()).collect::<Vec<_>>(), ["Which colour?", "Which size?"]);
        assert!(req.options.is_empty());

        // Answered: nothing open. Two open calls: none. One of two answered:
        // the other.
        let (_d, f) = claude_asks(std::slice::from_ref(&one), &[0]);
        assert_eq!(record_question("b_1", f.projection()), None);
        let (_d, f) = claude_asks(&[one.clone(), two.clone()], &[]);
        assert_eq!(record_question("b_1", f.projection()), None);
        let (_d, f) = claude_asks(&[one.clone(), two.clone()], &[0]);
        assert_eq!(record_question("b_1", f.projection()).map(|q| q.questions.len()), Some(2));
        // A question without options (a typed answer only): none.
        let bare = serde_json::json!([question("Which colour?", &["Red"]), {"question": "Anything else?", "header": "More", "options": []}]);
        let (_d, f) = claude_asks(&[bare], &[]);
        assert_eq!(record_question("b_1", f.projection()), None);
        // No call in the record: none.
        let (_d, f) = long_form_record(1);
        assert_eq!(record_question("b_1", f.projection()), None);
    }

    /// The screens that leave a question to the record: nothing recognised
    /// (a read that worked), the input box without a draft, a dialog of a
    /// kind the reader does not know. Not a failed read, Yahui's own text,
    /// a draft, a menu, a view without a session, or a dialog it knows.
    #[test]
    fn only_a_screen_without_a_known_dialog_leaves_the_question_to_the_record() {
        assert!(no_known_dialog(&ScreenState::Unknown { why: "no_input_box" }));
        assert!(no_known_dialog(&EMPTY));
        assert!(no_known_dialog(&ScreenState::Input { input: InputBox::Unreadable }));
        assert!(!no_known_dialog(&ScreenState::Unknown { why: "read_failed" }));
        assert!(!no_known_dialog(&ScreenState::Unknown { why: "own_write" }));
        assert!(!no_known_dialog(&DRAFT));
        assert!(!no_known_dialog(&ScreenState::Menu { menu: scr::MenuKind::Picker, dismiss: None }));
        assert!(!no_known_dialog(&ScreenState::NoSession { view: "home" }));
        let known = tabbed_screen("ask2-1");
        assert!(!no_known_dialog(&ScreenState::Dialog { dialog: known.clone() }));
        let mut other = known;
        other.kind = DialogKind::Other;
        other.pages = None;
        assert!(!no_known_dialog(&ScreenState::Dialog { dialog: other.clone() }), "a dialog of kind other it answers");
        other.answer_in_terminal = Some("unknown_dialog");
        assert!(no_known_dialog(&ScreenState::Dialog { dialog: other }));
    }

    /// A Codex 0.170 record: a blocking `request_user_input` call with three
    /// questions in the running turn, unanswered.
    fn codex_form_record() -> (tempfile::TempDir, yahui_agents::Follower) {
        use serde_json::json;
        let ts = "2026-01-01T00:00:00.000Z";
        let r = |t: &str, p: serde_json::Value| json!({"timestamp": ts, "type": t, "payload": p}).to_string();
        let q = |id: &str, header: &str, text: &str, a: &str, b: &str| json!({"id":id,"header":header,"question":text,"options":[{"label":a,"description":"d"},{"label":b,"description":"d"}]});
        let args = json!({"questions":[
            q("crust", "Crust", "Which crust do you want?", "Thin", "Thick"),
            q("size", "Size", "Which size?", "Small", "Large"),
            q("drink", "Drink", "Which drink?", "Water", "Juice"),
        ]})
        .to_string();
        let lines = [
            r(
                "session_meta",
                json!({"id":"0199a0a0-0000-7000-8000-000000000005","timestamp":ts,"cwd":"/w","originator":"codex_cli_rs","cli_version":"0.170.0","source":"cli"}),
            ),
            r("event_msg", json!({"type":"task_started","turn_id":"t1"})),
            r("event_msg", json!({"type":"item_completed","turn_id":"t1","item":{"type":"UserMessage","id":"u1","content":[{"type":"text","text":"ask"}]}})),
            r("response_item", json!({"type":"function_call","name":"request_user_input","arguments":args,"call_id":"call_5"})),
        ];
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rollout-2026-01-01T00-00-00-0199a0a0-0000-7000-8000-000000000005.jsonl");
        std::fs::write(&path, lines.join("\n") + "\n").unwrap();
        let f = yahui_agents::read_all(&path, yahui_agents::codex::factory).unwrap();
        (dir, f)
    }

    /// Claude Code's usage-limit menu: a question with the options the
    /// screen shows, answered from the card; no title (the question is all
    /// it says). Before: no request (the screen read as unknown).
    #[test]
    fn claude_usage_limit_menu_is_a_question_request() {
        let d = form_screen("claude", "usage-limit-menu");
        let req = request_of(RequestId::from("rq_1"), "now", &d, None);
        assert_eq!((req.kind.clone(), req.title.as_deref(), req.message.is_none()), (RequestKind::Question, None, true));
        assert_eq!((req.unavailable, req.answer_by, req.blocking), (None, None, Some(true)));
        let labels: Vec<&str> = req.options.iter().map(|o| o.label.as_str()).collect();
        assert_eq!(labels, ["Stop and wait for limit to reset", "Wait here, then continue automatically at Dec 12 at 1am", "Switch to usage credits", "Upgrade your plan"]);
        assert!(req.options.iter().all(|o| o.kind == OptionKind::Submit && o.takes_text.is_none()));
        assert_eq!(req.options.iter().map(|o| o.id.as_str()).collect::<Vec<_>>(), ["o1", "o2", "o3", "o4"]);
        let [q] = req.questions.as_slice() else { panic!("{:?}", req.questions) };
        assert_eq!((q.text.as_str(), q.options.len(), q.allows_text), ("What do you want to do?", 4, None));
        assert_eq!(req.deadline, None);
    }

    /// A captured question form of agy, Codex, opencode or omp
    /// (`yahui-agents/tests/fixtures/screens/<agent>/form-*.txt`); Claude's
    /// usage-limit menu.
    fn form_screen(agent: &str, name: &str) -> Dialog {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../yahui-agents/tests/fixtures/screens").join(agent).join(format!("{name}.txt"));
        let s = scr::Screen::from_text(&std::fs::read_to_string(&p).unwrap());
        let read: fn(&scr::Screen) -> ScreenState = match agent {
            "codex" => scr::codex::read,
            "omp" => scr::pi::read_omp,
            "claude" => scr::claude::read,
            other => panic!("{other}"),
        };
        match read(&s) {
            ScreenState::Dialog { dialog } => dialog,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn agent_question_forms_are_one_request_answered_per_question() {
        // Codex: the record's questions, Submit only (Esc interrupts the turn).
        let (_d, f) = codex_form_record();
        let mut d = form_screen("codex", "form-q3-1");
        scr::ask::check(&mut d, Some(f.projection()));
        assert_eq!(d.answer_in_terminal, None);
        let req = request_of(RequestId::from("rq_1"), "now", &d, Some(f.projection()));
        assert_eq!((req.kind.clone(), req.unavailable.clone(), req.answer_by.clone()), (RequestKind::Question, None, Some(AnswerBy::Questions)));
        assert_eq!(req.questions.iter().map(|q| (q.id.as_str(), q.allows_text)).collect::<Vec<_>>(), [("crust", Some(true)), ("size", Some(true)), ("drink", Some(true))]);
        assert_eq!(req.options.iter().map(|o| (o.id.as_str(), o.kind.clone())).collect::<Vec<_>>(), [("submit", OptionKind::Submit)]);
        assert_eq!(req.types_text, Some(true));
        let mut no_paste = d.clone();
        no_paste.form.as_mut().unwrap().types_text = false;
        assert_eq!(request_of(RequestId::from("rq_1"), "now", &no_paste, Some(f.projection())).types_text, None);
        assert_eq!(req.tool_call.as_ref().map(|i| i.as_str()), Some("t:call_5"));
        // Answered in part in the terminal: left there.
        let mut d = form_screen("codex", "form-q3-2");
        scr::ask::check(&mut d, Some(f.projection()));
        let req = request_of(RequestId::from("rq_2"), "now", &d, Some(f.projection()));
        assert_eq!((req.unavailable, req.unavailable_detail.as_deref(), req.answer_by), (Some(UnavailableReason::AnswerInTerminal), Some("multiple_questions"), None));
        // No record (yet): its questions are not known.
        let mut d = form_screen("codex", "form-q3-1");
        scr::ask::check(&mut d, None);
        let req = request_of(RequestId::from("rq_3"), "now", &d, None);
        assert_eq!((req.unavailable, req.unavailable_detail.as_deref(), req.answer_by), (Some(UnavailableReason::AnswerInTerminal), Some("question_not_in_record"), None));
        // omp: the questions from its screen; its Esc cancel beside Submit.
        let mut d = form_screen("omp", "form-f1");
        scr::ask::check(&mut d, None);
        assert_eq!(d.answer_in_terminal, None);
        let req = request_of(RequestId::from("rq_4"), "now", &d, None);
        assert_eq!((req.unavailable, req.answer_by), (None, Some(AnswerBy::Questions)));
        assert_eq!(req.questions.iter().map(|q| q.id.as_str()).collect::<Vec<_>>(), ["q1", "q2", "q3"]);
        assert_eq!(req.options.iter().map(|o| (o.id.as_str(), o.kind.clone())).collect::<Vec<_>>(), [("submit", OptionKind::Submit), ("esc", OptionKind::Cancel)]);
        assert_eq!(req.types_text, Some(true));
    }

    /// A Codex 0.177 record in code mode: the prompt, then `calls` (call
    /// id, whether its result came: "aborted by user", the turn aborted).
    /// The model's code asks the question; the record holds it only as
    /// that code's text (invented).
    fn codex_exec_record(calls: &[(&str, bool)]) -> (tempfile::TempDir, yahui_agents::Follower) {
        use serde_json::json;
        let ts = "2026-01-03T04:00:00.000Z";
        let r = |t: &str, p: serde_json::Value| json!({"timestamp": ts, "type": t, "payload": p}).to_string();
        let mut lines = vec![
            r(
                "session_meta",
                json!({"id":"0199c0c0-0000-7000-8000-0000000000d3","timestamp":ts,"cwd":"/w","originator":"codex-tui","cli_version":"0.177.3","source":"cli","history_mode":"paginated"}),
            ),
            r("event_msg", json!({"type":"task_started","turn_id":"t1"})),
            r("event_msg", json!({"type":"item_completed","turn_id":"t1","item":{"type":"UserMessage","id":"u1","content":[{"type":"text","text":"ask"}]}})),
        ];
        let code = "const r = await tools.message_user__request_user_input({questions:[{id:\"trail\",header:\"Trail\",question:\"Which trail should the test hike take?\",options:[{label:\"Harbor\",description:\"Follow the harbor path.\"}]}]});\ntext(r);\n";
        for (call, _) in calls {
            lines.push(r("response_item", json!({"type":"custom_tool_call","status":"completed","call_id":call,"name":"exec","input":code})));
        }
        for (call, done) in calls {
            if *done {
                lines.push(r("response_item", json!({"type":"custom_tool_call_output","call_id":call,"output":"aborted by user after 4.2s"})));
                lines.push(r("event_msg", json!({"type":"turn_aborted","turn_id":"t1","reason":"interrupted"})));
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rollout-2026-01-03T04-00-00-0199c0c0-0000-7000-8000-0000000000d3.jsonl");
        std::fs::write(&path, lines.join("\n") + "\n").unwrap();
        let f = yahui_agents::read_all(&path, yahui_agents::codex::factory).unwrap();
        (dir, f)
    }

    /// Codex 0.177 asks from the model's code: the record has the open
    /// `exec` call and no question, the screen a form of one question drawn
    /// whole (`v177-ask-whole`, a test session). The request: the screen's
    /// question with its options, Submit, typed answers in the terminal,
    /// about the open call, its identity the call's with the screen's.
    /// Before: `question_not_in_record`.
    #[test]
    fn a_codex_question_asked_from_code_is_read_from_the_screen() {
        let (_d, f) = codex_exec_record(&[("call_ask", false)]);
        let mut d = form_screen("codex", "v177-ask-whole");
        scr::ask::check(&mut d, Some(f.projection()));
        assert_eq!(d.answer_in_terminal, None);
        let req = request_of(RequestId::from("rq_1"), "now", &d, Some(f.projection()));
        assert_eq!((req.kind.clone(), req.unavailable, req.answer_by.clone()), (RequestKind::Question, None, Some(AnswerBy::Questions)));
        assert_eq!(req.options.iter().map(|o| (o.id.as_str(), o.kind.clone())).collect::<Vec<_>>(), [("submit", OptionKind::Submit)]);
        let [q] = req.questions.as_slice() else { panic!("{:?}", req.questions) };
        assert_eq!((q.id.as_str(), q.text.as_str(), q.allows_text), ("q1", "Which trail should the test hike take?", Some(true)));
        assert_eq!(q.options.iter().map(|o| (o.id.as_str(), o.label.as_str())).collect::<Vec<_>>(), [("q1.o1", "Harbor"), ("q1.o2", "Meadow"), ("q1.o3", "Summit"), ("q1.o4", "Valley")]);
        assert_eq!(q.options[3].description.as_deref(), Some("A sheltered route through a quiet green valley."));
        // "None of the above" takes notes: typed in the terminal.
        assert_eq!(req.types_text, None);
        assert_eq!(req.tool_call.as_ref().map(|i| i.as_str()), Some("t:call_ask"));
        // Another call, the same screen: another request.
        let (_o, other) = codex_exec_record(&[("call_two", false)]);
        let mut o = form_screen("codex", "v177-ask-whole");
        scr::ask::check(&mut o, Some(other.projection()));
        assert_eq!(o.answer_in_terminal, None);
        assert_ne!(request_id("b_1", &d), request_id("b_1", &o));

        // Esc in the terminal: the call's result and the turn's end.
        let (_e, ended) = codex_exec_record(&[("call_ask", true)]);
        // Before the screen is read again: no longer answered from the card.
        let req = request_of(RequestId::from("rq_1"), "now", &d, Some(ended.projection()));
        assert_eq!((req.unavailable, req.unavailable_detail.as_deref(), req.answer_by), (Some(UnavailableReason::AnswerInTerminal), Some("question_not_in_record"), None));
        // The form read again (were it still drawn): another request, in the terminal.
        let mut e = form_screen("codex", "v177-ask-whole");
        scr::ask::check(&mut e, Some(ended.projection()));
        assert_eq!(e.answer_in_terminal, Some("question_not_in_record"));
        assert_ne!(request_id("b_1", &d), request_id("b_1", &e));
        // No open call at all, or two: in the terminal.
        for calls in [&[][..], &[("call_ask", false), ("call_two", false)][..]] {
            let (_n, n) = codex_exec_record(calls);
            let mut x = form_screen("codex", "v177-ask-whole");
            scr::ask::check(&mut x, Some(n.projection()));
            let req = request_of(RequestId::from("rq_1"), "now", &x, Some(n.projection()));
            assert_eq!((req.unavailable, req.unavailable_detail.as_deref()), (Some(UnavailableReason::AnswerInTerminal), Some("question_not_in_record")), "{calls:?}");
        }
    }

    /// The form read before the record had the call: once checked again
    /// with the record it is answered from the card under its new identity
    /// (the call's), seen from then. Before: the old id stayed until the
    /// next screen read, and an answer to it was `request_changed`.
    #[test]
    fn a_screen_question_checked_again_is_the_request_of_its_call() {
        let (_e, early) = codex_exec_record(&[]);
        let (_f, f) = codex_exec_record(&[("call_ask", false)]);
        let token = BindingToken::from("b_1");
        let mut d = form_screen("codex", "v177-ask-whole");
        scr::ask::check(&mut d, Some(early.projection()));
        assert_eq!(d.answer_in_terminal, Some("question_not_in_record"));
        let first = request_id(token.as_str(), &d);
        let mut o = ScreenObs { state: ScreenState::Dialog { dialog: d }, status: Some("blocked".into()), at: Instant::now(), record_rev: 1, follow_ups: 0, request: Some((first.clone(), "then".into())) };
        recheck(&mut o.state, Some(f.projection()));
        renew_request(&mut o, Some(&token));
        let d = o.state.dialog().unwrap();
        assert_eq!(d.answer_in_terminal, None);
        let (id, since) = o.request.clone().unwrap();
        assert_eq!(id, request_id(token.as_str(), d));
        assert!(id != first && since != "then");
        // Nothing changed since: the same request, seen from the same time.
        renew_request(&mut o, Some(&token));
        assert_eq!(o.request, Some((id, since)));
    }

    #[test]
    fn an_empty_box_is_read_again_while_the_agent_waits_for_input() {
        assert!(!due(Some(&obs(EMPTY, "done", DIALOG_EVERY)), Some("done"), 1, false));
        assert!(due(Some(&obs(EMPTY, "done", INPUT_EVERY)), Some("done"), 1, false));
        assert!(due(Some(&obs(EMPTY, "idle", INPUT_EVERY)), Some("idle"), 1, false));
        // No status: the box shown decides sending, so it is read again too.
        assert!(due(Some(&obs(EMPTY, "unknown", INPUT_EVERY)), Some("unknown"), 1, false));
        // Working: typed text goes into the agent's queue; not read for it.
        assert!(!due(Some(&obs(EMPTY, "working", INPUT_EVERY * 3)), Some("working"), 1, false));
    }

    #[test]
    fn a_held_message_is_read_again_while_the_agent_works() {
        assert!(due(Some(&obs(EMPTY, "working", DIALOG_EVERY)), Some("working"), 1, true));
        assert!(!due(Some(&obs(EMPTY, "working", Duration::from_millis(100))), Some("working"), 1, true));
    }

    /// The reason codes a request can carry to the chat page: its
    /// `unavailable` / the capabilities' reasons ([`UnavailableReason`]),
    /// an answer's refusal ([`NotSentReason`]) and `unavailable_detail`
    /// ([`scr::ANSWER_IN_TERMINAL_REASONS`]). The page words every one
    /// (`apple/Packages/YahuiApp/Tests/chat/request-reasons.json`, read by
    /// `requests.test.mjs`); this checks that file is the list. Rewrite it
    /// with `YAHUI_WRITE_REASONS=1`.
    #[test]
    fn the_chat_page_gets_every_request_reason() {
        use UnavailableReason as U;
        // Exhaustive: a new reason fails to compile here until it is listed.
        let all = |r: U| match r {
            U::ViewOnly
            | U::DialogUnreadable
            | U::AgentBusy
            | U::AtTerminalPrompt
            | U::Offline
            | U::SignedOut
            | U::NotSupported
            | U::NotBound
            | U::StatusUnknown
            | U::ReadOnlyChild
            | U::BindingChanged
            | U::NotWorking
            | U::NotReady
            | U::InputBusy
            | U::OutcomeUnknown
            | U::DraftPresent
            | U::RequestPending
            | U::MenuOpen
            | U::ScreenUnknown
            | U::AnswerInTerminal
            | U::SessionMoved
            | U::SessionUnclear
            | U::SessionUnverified
            | U::NothingHeld => r.word(),
        };
        let unavailable: Vec<String> = [
            U::ViewOnly,
            U::DialogUnreadable,
            U::AgentBusy,
            U::AtTerminalPrompt,
            U::Offline,
            U::SignedOut,
            U::NotSupported,
            U::NotBound,
            U::StatusUnknown,
            U::ReadOnlyChild,
            U::BindingChanged,
            U::NotWorking,
            U::NotReady,
            U::InputBusy,
            U::OutcomeUnknown,
            U::DraftPresent,
            U::RequestPending,
            U::MenuOpen,
            U::ScreenUnknown,
            U::AnswerInTerminal,
            U::SessionMoved,
            U::SessionUnclear,
            U::SessionUnverified,
            U::NothingHeld,
        ]
        .into_iter()
        .map(all)
        .collect();
        let not_sent: Vec<&str> = NotSentReason::KNOWN.iter().map(|r| r.as_str()).collect();
        // Every detail a reader or this module sets is listed.
        let sources = [
            include_str!("agent_screen.rs"),
            include_str!("../../yahui-agents/src/screen/codex.rs"),
            include_str!("../../yahui-agents/src/screen/claude.rs"),
            include_str!("../../yahui-agents/src/screen/pi.rs"),
            include_str!("../../yahui-agents/src/screen/agy.rs"),
            include_str!("../../yahui-agents/src/screen/opencode.rs"),
        ];
        let mut set = Vec::new();
        for src in sources {
            let src = src.split("#[cfg(test)]").next().unwrap_or(src);
            let lines: Vec<&str> = src.lines().collect();
            for (i, l) in lines.iter().enumerate() {
                if !l.contains("answer_in_terminal") || l.trim_start().starts_with("//") {
                    continue;
                }
                for l in &lines[i..(i + 12).min(lines.len())] {
                    for pre in ["Some(\"", "then_some(\"", "get_or_insert(\""] {
                        for (k, _) in l.match_indices(pre) {
                            let rest = &l[k + pre.len()..];
                            if let Some(end) = rest.find('"') {
                                set.push(rest[..end].to_owned());
                            }
                        }
                    }
                    let t = l.trim_end();
                    if t.ends_with(';') || t.ends_with(',') {
                        break;
                    }
                }
            }
        }
        for code in &set {
            assert!(scr::ANSWER_IN_TERMINAL_REASONS.contains(&code.as_str()), "{code} is set but not in ANSWER_IN_TERMINAL_REASONS");
        }
        assert!(set.iter().any(|c| c == "question_not_in_record") && set.iter().any(|c| c == "multi_select"), "{set:?}");
        let json = serde_json::to_string_pretty(&serde_json::json!({
            "about": "Reason codes a request card can be given (yahui-source agent_screen.rs test the_chat_page_gets_every_request_reason).",
            "unavailable": unavailable,
            "not_sent": not_sent,
            "answer_in_terminal": scr::ANSWER_IN_TERMINAL_REASONS,
        }))
        .unwrap()
            + "\n";
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apple/Packages/YahuiApp/Tests/chat/request-reasons.json");
        if std::env::var_os("YAHUI_WRITE_REASONS").is_some() {
            std::fs::write(&path, &json).unwrap();
        }
        let have = std::fs::read_to_string(&path).unwrap_or_default();
        assert_eq!(have, json, "{} is not the list; rewrite it with YAHUI_WRITE_REASONS=1", path.display());
    }

    /// A Claude Code permission read from a fixture of its reader.
    fn claude_permission(name: &str) -> Dialog {
        let screen = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../yahui-agents/tests/fixtures/screens/claude").join(format!("{name}.txt"));
        match scr::claude::read(&scr::Screen::from_text(&std::fs::read_to_string(screen).unwrap())) {
            ScreenState::Dialog { dialog } => dialog,
            other => panic!("{other:?}"),
        }
    }

    /// Why a Bash permission asks (the rows under the command) is the
    /// card's text before the question; the command keeps its own place. A
    /// permission without one says only its question. Before: only the
    /// question, the reason dropped.
    #[test]
    fn a_permissions_reason_is_its_message_before_the_question() {
        let req = request_of(RequestId::from("rq_1"), "now", &claude_permission("permission-bash-reason-child-52"), None);
        assert_eq!(req.message.and_then(|b| b.text).as_deref(), Some("Quoted text in this command can't be checked before it runs\n\nDo you want to proceed?"));
        assert_eq!(req.subject.and_then(|s| s.command).as_deref(), Some("printf '%s\\n' \"$(printf '%s' SYNTHETIC_CHILD)\" > /Users/example/test/outside/child.txt"));
        let req = request_of(RequestId::from("rq_2"), "now", &claude_permission("permission-bash-generic-reason"), None);
        assert_eq!(req.message.and_then(|b| b.text).as_deref(), Some("This command requires approval\n\nDo you want to proceed?"));
        let req = request_of(RequestId::from("rq_3"), "now", &claude_permission("permission-bash"), None);
        assert_eq!(req.message.and_then(|b| b.text).as_deref(), Some("Do you want to proceed?"));
        // Codex's "Reason:" row, the same way (before: no message).
        let screen = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../yahui-agents/tests/fixtures/screens/codex/permission-shell.txt");
        let ScreenState::Dialog { dialog } = scr::codex::read(&scr::Screen::from_text(&std::fs::read_to_string(screen).unwrap())) else { panic!("not a dialog") };
        let req = request_of(RequestId::from("rq_4"), "now", &dialog, None);
        assert_eq!(req.message.and_then(|b| b.text).as_deref(), Some("May I run ls -la with escalated permissions to test the approval dialog?"));
    }

    /// A request's options as (id, kind) pairs.
    fn offered_ids(req: &Request) -> Vec<(&str, &str)> {
        req.options.iter().map(|o| (o.id.as_str(), o.kind.as_str())).collect()
    }

    /// The dialog a screen shows to Codex's reader.
    fn codex_dialog(text: &str) -> Dialog {
        let s = if text.contains('\x1b') { scr::Screen::from_ansi(text) } else { scr::Screen::from_text(text) };
        match scr::codex::read(&s) {
            ScreenState::Dialog { dialog } => dialog,
            other => panic!("not a dialog: {other:?}"),
        }
    }

    /// A folder trust prompt read in a bound session is a `trust` request
    /// that names its folder, with the kinds its reader gives; an option
    /// that ends the agent (Codex's `⌃c quit`, Claude Code's "No, exit") is
    /// not offered in a session. Before: no folder, kinds from the words.
    #[test]
    fn a_bound_folder_trust_request_carries_its_folder() {
        let req = request_of(RequestId::from("rq_1"), "now", &codex_dialog(&codex_hooks::fixture("v177-folder-trust.ansi")), None);
        assert_eq!((req.kind.clone(), req.title.as_deref()), (RequestKind::Trust, Some("Folder access")));
        assert_eq!(req.subject.as_ref().map(|s| s.paths.clone()), Some(vec!["/Users/example/src/app".to_owned()]));
        assert_eq!(offered_ids(&req), [("o1", "allow_always")]);
        assert!(req.message.and_then(|b| b.text).is_some_and(|m| m.starts_with("Trust this folder? Codex can read, edit, and run files here")));

        let claude = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../yahui-agents/tests/fixtures/screens/claude/folder-trust.txt");
        let ScreenState::Dialog { dialog } = scr::claude::read(&scr::Screen::from_text(&std::fs::read_to_string(claude).unwrap())) else { panic!("not a dialog") };
        let req = request_of(RequestId::from("rq_2"), "now", &dialog, None);
        assert_eq!(req.kind, RequestKind::Trust);
        assert_eq!(offered_ids(&req), [("o2", "allow_always")]);
        assert_eq!(req.subject.map(|s| s.paths), Some(vec!["/Users/user/work/demo".to_owned()]));
    }

    /// Each view of Codex's hooks panel is a request that offers what its
    /// reader offers, under its ids and kinds: rows shown but not offered
    /// (events with nothing to review, the hook whose details show) are
    /// left out with their places kept, the legend's keys are offered under
    /// their names, the scroll as `more`; one event's request names the
    /// hook's command and file. Before: every row offered as `o<n>`, the
    /// keys and the scroll as further numbered rows, kinds from the words.
    #[test]
    fn a_hooks_view_offers_only_what_its_reader_offers() {
        let req = request_of(RequestId::from("rq_1"), "now", &codex_dialog(&codex_hooks::list(0, 5)), None);
        assert_eq!((req.kind.clone(), req.title.as_deref()), (RequestKind::Trust, Some("Hooks")));
        assert_eq!(offered_ids(&req), [("o6", "open"), ("o8", "open"), ("more", "open"), ("t", "allow_always"), ("esc", "skip")]);
        assert_eq!(req.message.and_then(|b| b.text).as_deref(), Some("Lifecycle hooks from config and enabled plugins.\n\n3 hooks need review before they can run."));

        let req = request_of(RequestId::from("rq_2"), "now", &codex_dialog(&codex_hooks::view(0)), None);
        assert_eq!(req.title.as_deref(), Some("SessionStart hooks"));
        assert_eq!(offered_ids(&req), [("o2", "open"), ("t", "allow_always"), ("esc", "cancel")]);
        let subject = req.subject.unwrap();
        assert_eq!((subject.command.as_deref(), subject.paths), (Some("/Users/example/bin/notify session-start"), vec!["/Users/example/.codex/hooks.json".to_owned()]));

        // The trusted hook under the cursor: Enter would toggle it. Back only.
        let req = request_of(RequestId::from("rq_3"), "now", &codex_dialog(&codex_hooks::view_trusted()), None);
        assert_eq!(offered_ids(&req), [("esc", "cancel")]);
    }
}

/// Codex 0.177's hook screens as the source's tests draw them, in the
/// shapes of the readers' `v177-hooks-*` and `v177-hook-view*` fixtures,
/// as text (the fake backend moves a text screen's cursor): the hook
/// prompt, the hooks list and one event's hooks.
#[cfg(test)]
pub(super) mod codex_hooks {
    /// A screen fixture of Codex's reader, as written.
    pub(in crate::agent) fn fixture(name: &str) -> String {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../yahui-agents/tests/fixtures/screens/codex").join(name);
        std::fs::read_to_string(p).unwrap()
    }

    /// The hook prompt, the cursor on option `cursor` (from 0).
    pub(in crate::agent) fn prompt(cursor: usize) -> String {
        let mut rows: Vec<String> = ["", "  Hooks need review", "  3 hooks are new or changed.", "  Hooks can run outside the sandbox after you trust them.", "", ""].map(String::from).to_vec();
        for (i, o) in ["Review hooks", "Trust all and continue", "Continue without trusting (hooks won't run)"].iter().enumerate() {
            rows.push(format!("{} {}. {o}", if i == cursor { "›" } else { " " }, i + 1));
        }
        rows.push(String::new());
        rows.push("  enter confirm · esc skip".into());
        rows.join("\n")
    }

    /// The list's events and the hooks each has to review: three, the last
    /// (Stop) below the list's fold.
    pub(in crate::agent) const EVENTS: [(&str, usize); 12] = [
        ("PreToolUse", 0),
        ("PermissionRequest", 0),
        ("PostToolUse", 0),
        ("PreCompact", 0),
        ("PostCompact", 0),
        ("SessionStart", 1),
        ("SessionEnd", 0),
        ("UserPromptSubmit", 1),
        ("SubagentStart", 0),
        ("SubagentStop", 0),
        ("Stop", 1),
        ("Interrupt", 0),
    ];

    /// The panel at the bottom of the session's screen.
    fn panel(rows: Vec<String>) -> String {
        let mut s = vec![String::new(); 25];
        s[1] = "  >_ OpenAI Codex (v0.177.4)".into();
        s[2] = "     /Users/example/work/app".into();
        s.extend(rows);
        s.join("\n")
    }

    /// The hooks list: eight event rows from `top` (`↑` and `↓` where rows
    /// are out of view), the cursor on event `cursor`.
    pub(in crate::agent) fn list(top: usize, cursor: usize) -> String {
        let review: usize = EVENTS.iter().map(|e| e.1).sum();
        let mut rows: Vec<String> = vec![
            "  Hooks".into(),
            "  Lifecycle hooks from config and enabled plugins.".into(),
            String::new(),
            format!("  ⚠ {review} hooks need review before they can run."),
            String::new(),
            "  Event                 Installed   Active      Review      Description".into(),
            if top > 0 { "↑" } else { "" }.into(),
        ];
        for (i, (name, n)) in EVENTS.iter().enumerate().skip(top).take(8) {
            rows.push(format!("{}{name:<22}{n:<12}{:<12}{n:<12}When it happens", if i == cursor { "› " } else { "  " }, 0));
        }
        rows.push(if top + 8 < EVENTS.len() { "↓" } else { "" }.into());
        rows.push(String::new());
        rows.push("  t trust all · enter review · esc close".into());
        panel(rows)
    }

    /// The hooks list once every hook is trusted.
    pub(in crate::agent) fn list_trusted() -> String {
        let mut rows: Vec<String> = vec!["  Hooks".into(), "  Lifecycle hooks from config and enabled plugins.".into(), String::new(), "  Event                 Installed   Active      Description".into(), String::new()];
        for (i, (name, n)) in EVENTS.iter().enumerate().take(8) {
            rows.push(format!("{}{name:<22}{n:<12}{n:<12}When it happens", if i == 5 { "› " } else { "  " }));
        }
        rows.extend(["↓", "", "  enter details · esc close"].map(String::from));
        panel(rows)
    }

    /// SessionStart's two hooks to review, the cursor and the details on
    /// hook `cursor` (0 or 1).
    pub(in crate::agent) fn view(cursor: usize) -> String {
        let hooks = [("Unnamed hook", "/Users/example/bin/notify session-start"), ("Nightly notes", "/Users/example/bin/notes --start")];
        let mut rows: Vec<String> = vec!["  SessionStart hooks".into(), "  2 hooks need review before they can run.".into(), String::new()];
        for (i, (name, _)) in hooks.iter().enumerate() {
            rows.push(format!("{}[!]  {}  {name} · new", if i == cursor { "› " } else { "  " }, i + 1));
        }
        rows.push(String::new());
        rows.push("  Event     SessionStart".into());
        rows.push("  Source    User config - /Users/example/.codex/hooks.json".into());
        rows.push(format!("  Command   {}", hooks[cursor].1));
        rows.extend(["  Mode      Sync", "  Timeout   10s", "  Trust     New hook - review required", "", "", "  t trust · esc back"].map(String::from));
        panel(rows)
    }

    /// One event's hooks after its only hook was trusted: the hook under
    /// the cursor, its toggle the legend's.
    pub(in crate::agent) fn view_trusted() -> String {
        let rows = [
            "  SessionStart hooks",
            "  Turn hooks on or off. Your changes are saved automatically.",
            "",
            "› [x]  1  Unnamed hook",
            "",
            "  Event     SessionStart",
            "  Source    User config - /Users/example/.codex/hooks.json",
            "  Command   /Users/example/bin/notify session-start",
            "  Mode      Sync",
            "  Timeout   10s",
            "  Trust     Trusted",
            "",
            "",
            "  space/enter toggle · esc back",
        ];
        panel(rows.map(String::from).to_vec())
    }
}
