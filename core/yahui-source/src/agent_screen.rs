//! The agent service's screen reads: what the bound agent's terminal shows
//! (input box, menu, dialog), the pending requests built from it, the
//! typing gate's screen check and answering a request by keys
//! (docs/03-agents/03.03-message-representation.md §6, §9).
//!
//! # When the screen is read (the bound)
//!
//! Never as a constant poll of every terminal. Only terminals whose agent
//! has a screen reader, whose runtime types into terminals, and whose
//! conversation is watched by some client (or that have a standing session
//! check, below) are read in the background, and only when something
//! suggests a dialog:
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
//!   while it works (the held message appears only then);
//! - every [`INPUT_EVERY`], whatever the status, while a session check
//!   that tells held sessions apart stands, whether or not a client
//!   watches its conversation: it is evidence only while the reads come
//!   without a gap (`agent_verify.rs`), so it stands until a menu or
//!   picker is read, the held sessions change or the reads stop.
//!
//! Plus one read before a prompt is typed and the reads of an answer. Each
//! read is one backend call returning the visible screen (a few KiB), with
//! a [`READ_TIMEOUT`].

use super::*;
use std::time::SystemTime;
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
/// times one began or ended, and whether one is under way; the same for
/// its own keys that change the screen ([`Quiet`]). Taken when a screen
/// read begins; the read overlapped a write (or those keys) when one was
/// under way then, or the mark changed before the read was recorded.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct WriteMark {
    pub epoch: u64,
    pub writing: bool,
    pub keys_epoch: u64,
    pub keys: bool,
}

impl WriteMark {
    /// Whether a read begun at this mark and recorded at `now` overlapped
    /// Yahui's own keys ([`Quiet`]): they go on now, or began or ended
    /// since it began.
    fn overlaps_keys(&self, now: &WriteMark) -> bool {
        now.keys || self.keys_epoch != now.keys_epoch
    }
}

/// How long Yahui's write stays under way after its gate is released when
/// the read after the prompt ([`AgentService::after_typed`]) does not end
/// it first (no reader, a read that fails or never runs): that read's
/// pause and its timeout, with room to spare.
pub(super) const OWN_WRITE_TAIL: Duration = Duration::from_secs(5);

/// Yahui's own writes into a terminal: from `deliver_prompt`'s first
/// write, past the gate's release, until the read after the prompt (or
/// [`OWN_WRITE_TAIL`] after the release): until the agent has redrawn its
/// emptied box, what a read sees there can still be the message. With it,
/// Yahui's own keys that change the screen ([`Quiet`]).
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct OwnWrite {
    epoch: u64,
    writing: bool,
    /// Set when the gate is released: the write ends by then at the latest.
    until: Option<Instant>,
    /// How many times Yahui's own keys began or ended, and how many go now.
    keys_epoch: u64,
    keys: u32,
}

impl OwnWrite {
    fn mark(&self) -> WriteMark {
        WriteMark { epoch: self.epoch, writing: self.writing && self.until.is_none_or(|u| Instant::now() < u), keys_epoch: self.keys_epoch, keys: self.keys > 0 }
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
    /// When the dialog's countdown ends ([`Dialog::ends`]), kept steady from
    /// read to read of the same request ([`steady_deadline`]).
    pub deadline: Option<SystemTime>,
    /// The backend's status report (the terminal's whole published status)
    /// as Yahui's own answer ended, when the read after its keys showed the
    /// input box: the dialog the backend reported went by that answer.
    /// Kept by the reads after it while the backend reports nothing new
    /// and they show the input box ([`AgentService::observe`]).
    pub answered: Option<TerminalStatus>,
}

impl ScreenObs {
    /// Whether the terminal's status `now` is still the report under which
    /// Yahui's own answer made its dialog go ([`ScreenObs::answered`]): a
    /// `blocked` in it is that dialog's, not a prompt the agent waits at.
    pub(super) fn answered_under(&self, now: Option<&TerminalStatus>) -> bool {
        self.answered.is_some() && self.answered.as_ref() == now
    }
}

/// How far a countdown read again may differ from the deadline kept for it
/// and still be the same countdown: a read lands anywhere within the second
/// the agent shows, and comes some time after the screen was drawn.
const DEADLINE_SLACK: Duration = Duration::from_secs(2);

/// The deadline of a dialog that shows `left` seconds at `now`: the one
/// `kept` from the last read of the same request while the two lie within
/// [`DEADLINE_SLACK`] (reads of 29, 28, 27 s do not move it by their own
/// jitter), else a new one (a countdown that starts again).
pub(super) fn steady_deadline(kept: Option<SystemTime>, left: u32, now: SystemTime) -> SystemTime {
    let read = now + Duration::from_secs(u64::from(left));
    match kept {
        Some(k) if k.duration_since(read).or_else(|_| read.duration_since(k)).is_ok_and(|d| d <= DEADLINE_SLACK) => k,
        _ => read,
    }
}

/// The id of the request a dialog is: the same while the same dialog is
/// shown to the same binding.
pub(super) fn request_id(token: &str, d: &Dialog) -> RequestId {
    // Codex's queued questions of one turn are one request, named by the
    // turn: the same while questions are answered, added or skipped, and
    // after the turn ended ([`lapsed_queue`]).
    match queue_turn(d) {
        Some(turn) => queue_id(token, turn),
        None => hashed_id(&format!("{token}\u{1f}{}", d.fingerprint())),
    }
}

/// The id of the request of Codex's queued questions of turn `turn`
/// ([`request_id`], [`lapsed_queue`]).
fn queue_id(token: &str, turn: &str) -> RequestId {
    hashed_id(&format!("{token}\u{1f}queue\u{1f}{turn}"))
}

fn hashed_id(fp: &str) -> RequestId {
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
/// [`Dialog::options`]: not one that leaves the session (`ends_agent`:
/// nothing in Yahui ends the agent process). Each is offered under
/// [`scr::ShownOption::id`] and answered by its form
/// ([`AgentService::carry_out`]); one chosen in the terminal only
/// (`in_terminal`) is offered as such and never pressed.
pub(super) fn offered(d: &Dialog) -> impl Iterator<Item = (usize, &scr::ShownOption)> {
    d.options.iter().enumerate().filter(|(_, o)| !o.ends_agent)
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
            in_terminal: o.in_terminal.then_some(true),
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
            in_terminal: None,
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
            in_terminal: None,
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
                in_terminal: None,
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
            in_terminal: None,
        });
    }
    // Codex's queued questions (one or several): each one from the record,
    // answered together with the submit option (one after the other in the
    // editor, [`scr::codex::QueueWalk`]) unless the panel is answered in the
    // terminal.
    let in_queue = queue_card(d);
    let queue = in_queue && d.answerable();
    // A form of several questions the screen shows whole that Yahui does
    // not answer (omp's): its questions, each with its own options, and no
    // option of its own (its rows are the questions' options).
    let shown = paged.is_none().then(|| scr::ask::shown_questions(d)).flatten();
    if shown.is_some() {
        options.clear();
    }
    if queue {
        options = vec![RequestOption {
            id: OptionId::from(SUBMIT_OPTION),
            label: "Submit".into(),
            kind: OptionKind::Submit,
            description: None,
            takes_text: None,
            scope: None,
            rule: None,
            in_terminal: None,
        }];
    }
    let questions = if let Some(qs) = paged.clone() {
        qs
    } else if in_queue {
        queued(d, record)
    } else if let Some(qs) = shown.clone() {
        qs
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
            secret_unknown: None,
            required: None,
        }]
    } else {
        Vec::new()
    };
    // What the agent takes when its countdown runs out, where it says: a
    // question's option on a form answered whole, else one of the dialog's.
    let default_option = d.ends.and_then(|e| e.with).and_then(|row| {
        let shown = d.options.get(row)?;
        match paged {
            Some(_) => questions.iter().flat_map(|q| &q.options).find(|o| o.label == shown.label).map(|o| o.id.clone()),
            None => options.iter().find(|o| o.id.as_str() == shown.id(row)).map(|o| o.id.clone()),
        }
    });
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
            asked.or_else(|| about(p, d, subject.command.as_deref()))
        })),
        // Who asks, where the screen says it (a sub-agent's permission in
        // Claude Code's main view: "· from the <name> agent" in its title).
        requester: d.requester.as_ref().map(|n| yahui_protocol::agent::AgentRef { task_id: None, name: Some(n.clone()), agent_type: None }),
        subject: (subject != RequestSubject::default()).then_some(subject),
        options,
        questions,
        created_at: Some(since.to_owned()),
        // The source's steady deadline ([`steady_deadline`]), set where the
        // request is published.
        deadline: None,
        default_option,
        // A queued question (Codex 0.172's asynchronous one): the agent keeps working meanwhile.
        blocking: Some(d.opens_with.is_none()),
        unavailable,
        unavailable_detail: detail,
        lapsed: None,
        // The form's write-in rows take the text Yahui types (where the
        // runtime can paste: `read_screen`).
        // Codex's queued questions too: "Other", or the field of one without
        // options (refused before any key where the runtime cannot paste:
        // `answer_queue`).
        types_text: ((paged.is_some() && (d.pages.as_ref().is_some_and(|p| p.types_text) || d.form.as_ref().is_some_and(|f| f.types_text))) || queue).then_some(true),
        answer_by: (paged.is_some() || queue).then_some(AnswerBy::Questions),
    }
}

/// The record's item a dialog is about: a plan approval's latest plan; a
/// question's open question call that asks the dialog's question (the
/// first: the agents show one form at a time, in call order), else the
/// latest open one; a permission's running call that runs the dialog's
/// `command`, else the latest running call that asks nothing (a question
/// call never needs a permission: Claude Code's Bash beside its
/// AskUserQuestion, observed).
fn about(p: &yahui_agents::Projection, d: &Dialog, command: Option<&str>) -> Option<ItemId> {
    let (items, _, _) = p.page(None, 40);
    let calls: Vec<(&ItemId, &ToolCall)> = items
        .iter()
        .filter_map(|it| match &it.body {
            ItemBody::ToolCall(t) => Some((&it.id, &**t)),
            _ => None,
        })
        .collect();
    let running = |t: &ToolCall| matches!(t.state, ToolState::Running | ToolState::Preparing);
    let words = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let pick = match d.kind {
        DialogKind::PlanApproval | DialogKind::ModeExit => calls.iter().rev().find(|(_, t)| t.kind == ToolKind::Plan || matches!(t.display, Some(ToolDisplay::Plan { .. }))),
        DialogKind::Question => {
            // Codex 0.172's asynchronous question: its call ends at once.
            let open: Vec<_> = calls
                .iter()
                .filter(|(_, t)| t.name == "request_user_input_async" || (running(t) && (matches!(t.display, Some(ToolDisplay::Question { .. })) || t.kind == ToolKind::Other)))
                .collect();
            let asked = d.question.as_deref().or_else(|| d.form.as_ref().and_then(|f| f.fields.first()).map(|f| f.question.as_str())).map(words);
            let asks = |t: &ToolCall| matches!((&t.display, &asked), (Some(ToolDisplay::Question { questions, .. }), Some(a)) if questions.iter().any(|q| words(&q.text) == *a));
            open.iter().find(|(_, t)| asks(t)).or(open.last()).copied()
        }
        _ => {
            let open: Vec<_> = calls.iter().filter(|(_, t)| running(t) && !matches!(t.display, Some(ToolDisplay::Question { .. }))).collect();
            let wanted = command.map(words);
            let runs = |t: &ToolCall| matches!((&t.display, &wanted), (Some(ToolDisplay::Shell { command: c, .. }), Some(w)) if words(c) == *w);
            open.iter().rev().find(|(_, t)| runs(t)).or(open.last()).copied()
        }
    };
    pick.map(|(id, _)| (*id).clone())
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
/// unanswered ones when the turn ends ([`lapsed_queue`]).
pub(super) fn pending_async(p: &yahui_agents::Projection) -> Vec<(ItemId, Question)> {
    // Only a running turn's: Codex drops a turn's queued questions when it ends (measured with 0.172
    // and 0.177.3), and while a new turn's first record line is not read yet the current turn is the
    // ended one, whose unanswered question would otherwise fill the new panel (seen live: the
    // previous turn's options on the card for a few seconds).
    if !matches!(p.current_turn().map(|t| &t.state), Some(yahui_protocol::agent::TurnState::Running)) {
        return Vec::new();
    }
    unanswered_async(p)
}

/// [`pending_async`] whether the current turn runs or has ended.
fn unanswered_async(p: &yahui_agents::Projection) -> Vec<(ItemId, Question)> {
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

/// The first `subject` line of Codex's queue panel filled from the record
/// ([`fill_collapsed`]), before the turn's id; the lines after it are the
/// card's ids of the questions Codex holds ([`queue_key`]), in order (none
/// while that is not known).
const QUEUE_TURN: &str = "turn ";

/// The turn of Codex's queue panel filled from the record
/// ([`fill_collapsed`]): one card, one question or several, answered one
/// question after the other ([`scr::codex::QueueWalk`]), or read-only while
/// the record does not say which questions Codex holds.
fn queue_turn(d: &Dialog) -> Option<&str> {
    let counts = d.progress.as_deref().is_some_and(|p| p.ends_with(" question") || p.ends_with(" questions"));
    (d.kind == DialogKind::Question && d.opens_with.is_some() && counts).then(|| d.subject.first()?.strip_prefix(QUEUE_TURN)).flatten()
}

fn queue_card(d: &Dialog) -> bool {
    queue_turn(d).is_some()
}

/// The questions of the queue card ([`queue_card`]): the record's
/// pending ones Codex holds ([`fill_collapsed`]), each with an id made of
/// its call's and its own and option ids made of it, so they stay the same
/// while others are answered or skipped; a typed answer where Yahui
/// answers them ("Other", or the text alone on a question without
/// options: [`scr::codex::QueueWalk`]).
pub(super) fn queued(d: &Dialog, record: Option<&yahui_agents::Projection>) -> Vec<Question> {
    let held = d.subject.get(1..).unwrap_or_default();
    let answers = d.answerable();
    record
        .map(pending_async)
        .unwrap_or_default()
        .into_iter()
        .filter(|(call, q)| held.iter().any(|h| *h == queue_key(call, q).as_str()))
        .map(|(call, q)| queue_question(&call, q, answers))
        .collect()
}

/// A queued question's id on the card: its call's and its own.
fn queue_key(call: &ItemId, q: &Question) -> QuestionId {
    QuestionId::from(format!("{call}/{}", q.id))
}

/// A queued question as the queue card carries it ([`queued`]).
fn queue_question(call: &ItemId, mut q: Question, answers: bool) -> Question {
    q.id = queue_key(call, &q);
    for (j, o) in q.options.iter_mut().enumerate() {
        o.id = OptionId::from(format!("{}.o{}", q.id, j + 1));
    }
    q.allows_text = answers.then_some(true);
    q
}

/// Codex's queued questions after the turn that asked them ended (03.03
/// §9): Codex drops them then (observed 0.177.3: its panel goes with the
/// turn, its key opens nothing on the idle screen, and the next turn does
/// not bring them back), and a model often ends its turn right after
/// asking. The queue card's request stays the same question form: the same
/// id and question ids ([`queue_id`], [`queue_question`]), the submit
/// option, a typed answer for each question (a lone one without options
/// too: no page is needed), answered by one message that carries the
/// answers ([`lapsed_reply`], [`AgentService::answer`]), until the next
/// turn begins or the record holds their answers. It says so (`lapsed:
/// turn_ended`) and offers `dismiss` beside `submit`, which puts it away
/// with nothing sent ([`AgentService::dismiss`], [`lapsed_offered`]).
/// None while the current turn runs (the panel's card, [`queue_card`]), or
/// for no such question. Offered to whichever process holds the
/// conversation now, one that resumed it after the turn ended too (Codex
/// does not ask them again). The questions are the ones the record shows
/// neither answered nor `gone` (seen leaving Codex's queue unanswered:
/// skipped in the terminal, [`QueueSeen`]); one skipped while Yahui did not
/// see it go is offered again.
pub(super) fn lapsed_queue(token: &str, record: &yahui_agents::Projection, gone: &[QuestionId]) -> Option<Request> {
    let turn = record.current_turn().filter(|t| !matches!(t.state, yahui_protocol::agent::TurnState::Running))?;
    let all = without(unanswered_async(record), gone);
    let (call, _) = all.first()?;
    let option = |id: &str, label: &str, kind: OptionKind| RequestOption { id: OptionId::from(id), label: label.into(), kind, description: None, takes_text: None, scope: None, rule: None, in_terminal: None };
    Some(Request {
        id: queue_id(token, turn.id.as_str()),
        kind: RequestKind::Question,
        title: Some("Question".into()),
        message: None,
        created_at: record.item(call).and_then(|it| it.created_at.clone()),
        tool_call: Some(call.clone()),
        subject: None,
        options: vec![option(SUBMIT_OPTION, "Submit", OptionKind::Submit), option(DISMISS_OPTION, "Dismiss", OptionKind::Dismiss)],
        questions: all.into_iter().map(|(call, q)| queue_question(&call, q, true)).collect(),
        requester: None,
        deadline: None,
        default_option: None,
        blocking: Some(false),
        unavailable: None,
        unavailable_detail: None,
        types_text: Some(true),
        answer_by: Some(AnswerBy::Questions),
        lapsed: Some(LapseReason::TurnEnded),
    })
}

/// [`lapsed_queue`] unless it was put away: `dismissed` is the turn whose
/// lapsed questions the user dismissed in this conversation ([`Dismissed`]),
/// which hides them while it is the current turn.
pub(super) fn lapsed_offered(token: &str, record: &yahui_agents::Projection, dismissed: Option<&TurnId>, gone: &[QuestionId]) -> Option<Request> {
    if dismissed.is_some_and(|t| record.current_turn_id() == Some(t)) {
        return None;
    }
    lapsed_queue(token, record, gone)
}

/// `qs` (a call's item, a question) without the ones whose card ids are `gone`.
fn without(qs: Vec<(ItemId, Question)>, gone: &[QuestionId]) -> Vec<(ItemId, Question)> {
    qs.into_iter().filter(|(c, q)| !gone.contains(&queue_key(c, q))).collect()
}

/// What the screen showed of Codex's queued questions in the current turn
/// of one terminal, to tell which of the record's pending questions Codex
/// still holds. A skip in the question editor (⌃]) writes nothing to the
/// record, and the collapsed panel shows only a count; the open editor
/// shows one page, "k of N" (no such row when one is left) and its
/// question. Pages seen while the count stays the same fix positions of the
/// held questions among the record's pending ones; where they leave no
/// choice the questions between them, before the first page or after the
/// last are known to have left the queue (skipped, or answered in the
/// terminal before the record shows it). Only reads Yahui makes anyway
/// (the user's own editor, and Yahui's walk) teach it; nothing is pressed
/// to look. A panel that counts more than the pending questions not known
/// gone forgets what was learned.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct QueueSeen {
    turn: Option<TurnId>,
    /// The count the last read showed and the pending questions then (card ids).
    count: usize,
    pending: Vec<QuestionId>,
    /// The question seen at each page (from 1) while the count was `count`.
    at: std::collections::BTreeMap<usize, QuestionId>,
    gone: Vec<QuestionId>,
}

impl QueueSeen {
    /// The questions known to have left Codex's queue in the record's current turn.
    pub(super) fn gone(&self, record: &yahui_agents::Projection) -> &[QuestionId] {
        match (&self.turn, record.current_turn_id()) {
            (Some(t), Some(now)) if t == now => &self.gone,
            _ => &[],
        }
    }

    /// Learns from one read: Codex's collapsed panel, or a page of its open
    /// question editor ([`editor_page`]), in a running turn.
    pub(super) fn saw(&mut self, d: &Dialog, record: &yahui_agents::Projection) {
        let page = editor_page(d);
        let n = match page {
            Some((_, n)) => n,
            None if is_collapsed(d) => count(d),
            None => return,
        };
        let pending = pending_async(record);
        let Some(turn) = record.current_turn_id().filter(|_| !pending.is_empty()) else { return };
        if self.turn.as_ref() != Some(turn) {
            *self = QueueSeen { turn: Some(turn.clone()), ..Default::default() };
        }
        let ids: Vec<QuestionId> = pending.iter().map(|(c, q)| queue_key(c, q)).collect();
        if n != self.count || ids != self.pending {
            self.at.clear();
            self.count = n;
            self.pending = ids;
        }
        let held = without(pending, &self.gone);
        if held.len() < n && self.pending.len() >= n {
            self.gone.clear();
            self.at.clear();
            return;
        }
        let Some((k, _)) = page.filter(|(k, n)| *k >= 1 && k <= n) else { return };
        let text = scr::squash(d.question.as_deref().unwrap_or_default());
        let hits: Vec<usize> = held.iter().enumerate().filter(|(_, (_, q))| scr::squash(&q.text) == text).map(|(i, _)| i).collect();
        let [i] = hits[..] else { return };
        let id = queue_key(&held[i].0, &held[i].1);
        self.at.retain(|p, q| *p != k && *q != id);
        self.at.insert(k, id.clone());
        let place = |at: &std::collections::BTreeMap<usize, QuestionId>| -> Option<Vec<(usize, usize)>> {
            let marks: Vec<(usize, usize)> = at.iter().map(|(p, q)| held.iter().position(|(c, x)| queue_key(c, x) == *q).map(|i| (*p, i))).collect::<Option<_>>()?;
            let fits = marks.windows(2).all(|w| w[1].1 > w[0].1 && w[1].1 - w[0].1 >= w[1].0 - w[0].0)
                && marks.first().is_some_and(|(p, i)| *i + 1 >= *p)
                && marks.last().is_some_and(|(p, i)| held.len() - i >= n - p + 1);
            fits.then_some(marks)
        };
        let marks = match place(&self.at) {
            Some(m) => m,
            None => {
                self.at = [(k, id)].into();
                match place(&self.at) {
                    Some(m) => m,
                    None => return,
                }
            }
        };
        let mut left = Vec::new();
        if let Some(&(1, i)) = marks.first() {
            left.extend(0..i);
        }
        for w in marks.windows(2) {
            if w[1].0 == w[0].0 + 1 {
                left.extend(w[0].1 + 1..w[1].1);
            }
        }
        if let Some(&(_, i)) = marks.last().filter(|(p, _)| *p == n) {
            left.extend(i + 1..held.len());
        }
        self.gone.extend(left.into_iter().map(|i| queue_key(&held[i].0, &held[i].1)));
    }
}

/// A page of Codex's open question editor ([`scr::codex`]'s
/// `question_editor`): (its place, the questions it holds), "k of N", or
/// one alone without such a row.
pub(super) fn editor_page(d: &Dialog) -> Option<(usize, usize)> {
    if d.kind != DialogKind::Question || d.opens_with.is_some() || d.form.is_some() || d.pages.is_some() || d.esc != EscMeaning::Back || d.question.is_none() {
        return None;
    }
    match d.progress.as_deref() {
        None => Some((1, 1)),
        Some(p) => {
            let (k, n) = p.split_once(" of ")?;
            Some((k.parse().ok()?, n.parse().ok()?))
        }
    }
}

/// The count of Codex's collapsed panel ("2 questions"), 0 when unreadable.
fn count(d: &Dialog) -> usize {
    d.progress.as_deref().and_then(|p| p.split(' ').next()).and_then(|n| n.parse().ok()).unwrap_or(0)
}

/// A conversation's lapsed questions the user put away (the `dismiss`
/// option of [`lapsed_queue`]'s request): the turn that asked them. Kept in
/// the source's state directory ([`DISMISSED_FILE`]) so a restarted source,
/// or a process that resumed the conversation, does not offer them again;
/// forgotten once a later turn is current ([`dismissal_stale`]), when they
/// would no longer be offered anyway.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct Dismissed {
    pub conversation_id: ConversationId,
    pub turn_id: TurnId,
}

/// The dismissed lapsed requests' file in the source's state directory.
pub const DISMISSED_FILE: &str = "dismissed-requests.json";

/// Whether the mark of turn `turn` is forgotten: the record has read that
/// turn and another one is current (the next turn began). A record still
/// being read, which has not reached the turn, keeps it.
pub(super) fn dismissal_stale(turn: &TurnId, record: &yahui_agents::Projection) -> bool {
    record.turn(turn.as_str()).is_some() && record.current_turn_id().is_some_and(|t| t != turn)
}

/// The message that answers [`lapsed_queue`]'s request `ans` (the submit
/// option): one block per answered question, in the questions' order, in
/// the form Codex sends an answer to the model
/// ([`yahui_agents::codex::async_reply_message`]): an option's label, or
/// the typed text (checked as a prompt's is). A question without an answer
/// is left out; refused before anything is typed (`option_gone`): another
/// option, an unknown question or one answered twice, an option that is not
/// the question's, an option and text together, no answer at all.
pub(super) fn lapsed_reply(record: &yahui_agents::Projection, ans: &RequestAnswer, gone: &[QuestionId]) -> Result<String, ApiError> {
    if ans.option_id.as_str() != SUBMIT_OPTION {
        return Err(not_sent(NotSentReason::OptionGone, None, "these questions are answered together, with the submit option"));
    }
    // (the call, the question as the card has it, its id in the record)
    let all: Vec<(ItemId, Question, QuestionId)> = without(unanswered_async(record), gone)
        .into_iter()
        .map(|(call, q)| {
            let own = q.id.clone();
            (call.clone(), queue_question(&call, q, true), own)
        })
        .collect();
    let mut seen = Vec::new();
    for a in &ans.answers {
        if seen.contains(&&a.question_id) || !all.iter().any(|(_, q, _)| q.id == a.question_id) {
            return Err(not_sent(NotSentReason::OptionGone, None, "the answers are not one for each question"));
        }
        seen.push(&a.question_id);
    }
    let mut replies: Vec<(ItemId, QuestionId, String, String)> = Vec::new();
    for (call, q, own) in &all {
        let Some(a) = ans.answers.iter().find(|a| a.question_id == q.id) else { continue };
        let text = a.text.as_deref().filter(|t| !t.trim().is_empty());
        let answer = match (a.option_ids.as_slice(), text) {
            ([], None) => continue,
            ([o], None) => match q.options.iter().find(|x| &x.id == o) {
                Some(x) => x.label.clone(),
                None => return Err(not_sent(NotSentReason::OptionGone, None, "no such option on the question")),
            },
            ([], Some(t)) => scr::answer_text(t).map_err(|r| refusal(ApiErrorCode::Unknown("invalid_input".into()), &r.word(), "the answer's text cannot be typed"))?,
            _ => return Err(not_sent(NotSentReason::OptionGone, None, "a question takes one of its options or text")),
        };
        replies.push((call.clone(), own.clone(), q.text.clone(), answer));
    }
    let list: Vec<(&ItemId, &QuestionId, &str, &str)> = replies.iter().map(|(c, q, t, a)| (c, q, t.as_str(), a.as_str())).collect();
    if list.is_empty() {
        return Err(not_sent(NotSentReason::OptionGone, None, "no question has an answer"));
    }
    yahui_agents::codex::async_reply_message(&list).ok_or_else(|| not_sent(NotSentReason::AnswerInTerminal, None, "the record's questions cannot be named in a message"))
}

/// Fills a collapsed question from the record: the queue card of the
/// running turn ([`queue_turn`]: the turn and the held questions' ids as
/// its subject), the first held question's text and options (numbered as
/// Codex shows them when opened, with Codex's "Other" last, which takes a
/// typed answer, or the one text field of a question without options).
///
/// The screen counts the questions Codex still holds; they are the
/// record's pending ones but those known to have left its queue (`gone`,
/// [`QueueSeen`]). The record can hold more: a question skipped in the
/// terminal (⌃], nothing recorded; any one, not only the first) or an
/// answer queued behind the running turn (recorded once it is sent). Then
/// which ones Codex holds is not known: the card lists none and is answered
/// in the terminal (`question_not_in_record`) until the open editor shows
/// which went or the record catches up ([`recheck`], the next screen
/// read). The record can hold fewer (the screen can be read before the
/// record line is): the same. Answering checks each page the editor shows
/// against the record's question before any key on it
/// ([`scr::codex::QueueWalk`]).
pub(super) fn fill_collapsed(d: &mut Dialog, record: Option<&yahui_agents::Projection>, gone: &[QuestionId]) {
    let n = count(d);
    let pending = record.map(pending_async).unwrap_or_default();
    // Named by the turn once the record holds a question of it (before
    // that, the current turn can be the one before).
    let turn = record.and_then(|p| p.current_turn_id()).filter(|_| !pending.is_empty());
    d.subject = turn.map(|t| vec![format!("{QUEUE_TURN}{t}")]).unwrap_or_default();
    let held = without(pending, gone);
    if n == 0 || held.len() != n {
        d.answer_in_terminal.get_or_insert("question_not_in_record");
        return;
    }
    let (_, first) = &held[0];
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
    if d.options.is_empty() && n == 1 {
        // A question without options queued alone: typed in the terminal
        // (its page with no other question queued was never seen).
        d.answer_in_terminal.get_or_insert("no_options");
    } else if d.options.is_empty() {
        // The editor's one row of a question without options, which takes
        // the typed answer.
        d.options.push(scr::ShownOption { label: "Type your answer".into(), takes_text: true, ..Default::default() });
    } else {
        let k = d.options.len() as u32 + 1;
        d.options.push(scr::ShownOption { label: "Other".into(), digit: Some(k), key: None, description: None, takes_text: true, ends_agent: false, ..Default::default() });
    }
    d.subject.extend(held.iter().map(|(c, q)| queue_key(c, q).to_string()));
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

/// A question read before its call was in the record
/// (`question_not_in_record`: a new watch reads the screen before it reads
/// the record; the terminal's status changes the moment the agent shows
/// the question, while its record line may not be read yet) checked again
/// against the record as it is now, each time the record is brought up to
/// date: a form ([`check_pages`], `scr::ask::check`), a collapsed question
/// filled ([`fill_collapsed`]); any other state as it is.
pub(super) fn recheck(state: &mut ScreenState, record: Option<&yahui_agents::Projection>, gone: &[QuestionId]) {
    let ScreenState::Dialog { dialog } = state else { return };
    if dialog.answer_in_terminal != Some("question_not_in_record") || record.is_none() {
        return;
    }
    if is_collapsed(dialog) {
        dialog.answer_in_terminal = None;
        fill_collapsed(dialog, record, gone);
    } else if scr::pages::answered_together(dialog) {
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
/// again, seen from now when it changed. Its deadline stays: the screen
/// read, and so its countdown, is the same.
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

/// Whether a read that shows no dialog its reader knows can show a picker
/// to answer by a row's number: nothing recognised, or a dialog of a kind
/// the reader does not know; not the input box (a picker replaces it).
pub(super) fn pickable(state: &ScreenState) -> bool {
    no_known_dialog(state) && !matches!(state, ScreenState::Input { .. })
}

/// Whether the questions of the record's one open call can be answered by
/// a row's number on `screen` ([`scr::numbered_pick`]): one question of
/// one choice whose options are the screen's numbered rows. Why not, else.
pub(super) fn picked(questions: &[Question], screen: &scr::Screen) -> Result<(), &'static str> {
    let [q] = questions else { return Err("multiple_questions") };
    if q.multi_select == Some(true) {
        return Err("multi_select");
    }
    scr::numbered_pick(screen, &q.options.iter().map(|o| o.label.as_str()).collect::<Vec<_>>())
}

/// The question the record says the agent asks (03.03 §6 "A question only
/// the record shows"): the one open question call of the current turn
/// ([`scr::pages::open_calls`]), every question with options; none for no
/// such call, or several. Its id comes from the binding `token` and the
/// call. Answered in the terminal, unless `screen` (the screen read, of an
/// agent whose pickers take a row's number, showing no dialog its reader
/// knows) shows its options as numbered rows ([`picked`]): then answered
/// from Yahui by the option's number key. When it stands (the screen, the
/// status, the binding) is the caller's.
pub(super) fn record_question(token: &str, record: &yahui_agents::Projection, screen: Option<&scr::Screen>) -> Option<Request> {
    let [call] = <[scr::pages::OpenCall; 1]>::try_from(scr::pages::open_calls(record)).ok()?;
    if call.questions.iter().any(|q| q.options.is_empty()) {
        return None;
    }
    let by_number = screen.is_some_and(|s| picked(&call.questions, s).is_ok());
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
                in_terminal: None,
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
        unavailable: (!by_number).then_some(UnavailableReason::AnswerInTerminal),
        unavailable_detail: (!by_number).then(|| "unknown_dialog".to_owned()),
        lapsed: None,
        types_text: None,
        answer_by: None,
    })
}

/// What the record shows answered to the first question of call `item`
/// (the labels chosen and any text): `None` while the call has no answer
/// and has not ended; empty when it ended without one (declined,
/// interrupted).
pub(super) fn recorded_choice(record: &yahui_agents::Projection, item: &ItemId) -> Option<Vec<String>> {
    let ItemBody::ToolCall(t) = &record.item(item)?.body else { return None };
    let ended = !matches!(t.state, ToolState::Running | ToolState::Preparing);
    let answer = match &t.display {
        Some(ToolDisplay::Question { questions, answers }) => {
            let q = questions.first()?;
            answers.iter().find(|a| a.question_id.as_ref() == Some(&q.id) || a.question.as_deref().map(scr::squash) == Some(scr::squash(&q.text))).map(|a| a.answers.clone())
        }
        _ => None,
    };
    answer.or_else(|| ended.then(Vec::new))
}

/// How long an answer by a row's number waits for the record to show it.
const RECORD_WAIT: Duration = Duration::from_secs(5);

/// The option of a paged dialog's request (`answer_by: questions`): it
/// sends the answers given for every question.
const SUBMIT_OPTION: &str = "submit";

/// The option of a lapsed request ([`lapsed_queue`]) that puts it away:
/// nothing reaches the agent ([`AgentService::dismiss`]).
const DISMISS_OPTION: &str = "dismiss";

/// Whether a background read of this terminal is due. `checking`: a
/// session check that tells held sessions apart stands (it lasts only while
/// the reads come, `verify::Checked`).
pub(super) fn due(obs: Option<&ScreenObs>, status: Option<&str>, record_rev: u64, held: bool, checking: bool) -> bool {
    let Some(o) = obs else { return true };
    let age = o.at.elapsed();
    if held && status == Some("working") && age >= DIALOG_EVERY {
        return true;
    }
    if checking && age >= INPUT_EVERY {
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

/// Marks a terminal quiet until dropped: Yahui is changing its screen with
/// keys, and [`AgentService::observe`] records no read that overlaps them
/// (made meanwhile, or begun before and recorded after: [`WriteMark`]).
pub(super) struct Quiet<'a>(&'a AgentService, TerminalId);

impl<'a> Quiet<'a> {
    pub(super) fn mark(svc: &'a AgentService, t: &TerminalId) -> Self {
        let mut inner = svc.inner.lock().unwrap();
        let w = inner.writes.entry(t.clone()).or_default();
        w.keys_epoch += 1;
        w.keys += 1;
        Quiet(svc, t.clone())
    }
}

impl Drop for Quiet<'_> {
    fn drop(&mut self) {
        let mut inner = self.0.inner.lock().unwrap();
        let w = inner.writes.entry(self.1.clone()).or_default();
        w.keys_epoch += 1;
        w.keys = w.keys.saturating_sub(1);
    }
}

/// A refusal of an answer: nothing answered; `reason` in
/// `error.details.reason` (and `current_request_id` when another request
/// is shown).
pub(super) fn not_sent(reason: NotSentReason, current: Option<RequestId>, msg: &str) -> ApiError {
    let code = match reason {
        // `partly_answered`: the agent took some of the answers, so the
        // request answered is no longer the one shown (the same id, fewer
        // questions): answered again after a fresh read, as a changed one.
        NotSentReason::RequestGone | NotSentReason::RequestChanged | NotSentReason::PartlyAnswered => ApiErrorCode::TargetStale,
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
            // Codex's queued questions: what this read shows of them
            // ([`QueueSeen`]) before the panel is filled.
            if is_collapsed(dialog) || editor_page(dialog).is_some() {
                self.with_record(terminal, |p| {
                    let gone = p.map(|p| {
                        let mut inner = self.inner.lock().unwrap();
                        let seen = inner.queues.entry(terminal.clone()).or_default();
                        seen.saw(dialog, p);
                        seen.gone(p).to_vec()
                    });
                    if is_collapsed(dialog) {
                        fill_collapsed(dialog, p, gone.as_deref().unwrap_or_default());
                    }
                });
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
        // Whether this read shows messages the agent holds: one of the
        // facts that correct the backend's word to working
        // ([`super::Bind::works_by_screen`]); a change publishes the
        // terminal again.
        let changed = inner.bindings.get_mut(terminal).is_some_and(|b| {
            let holds = b.agent.queue.filter(|_| !b.agent.queue_from_records).is_some_and(|f| !f(&screen).is_empty());
            std::mem::replace(&mut b.screen_holds, holds) != holds
        });
        inner.shown.insert(native.to_owned(), Arc::new(screen));
        drop(inner);
        if changed {
            self.engine.republish();
        }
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
    /// that overlapped Yahui's own keys ([`Quiet`]) is not recorded; one
    /// that overlapped Yahui's own write (one under way when it began, or
    /// begun or ended before it is recorded here) records no draft
    /// ([`without_own_text`]); the caller still acts on what it saw.
    pub(super) fn observe(&self, t: &TerminalId, token: Option<&BindingToken>, state: ScreenState, begun: WriteMark, status: Option<String>, record_rev: u64) {
        self.observe_answered(t, token, state, begun, status, record_rev, None);
    }

    /// [`Self::observe`]; `answered`: the backend's status report as
    /// Yahui's own answer ended, for the read after its keys
    /// ([`ScreenObs::answered`]). The report stands, on this read and the
    /// ones after it, while the terminal's status is still that report and
    /// the read shows the input box; any other report the backend makes
    /// after it ends it, `blocked` again included.
    #[allow(clippy::too_many_arguments)]
    fn observe_answered(&self, t: &TerminalId, token: Option<&BindingToken>, state: ScreenState, begun: WriteMark, status: Option<String>, record_rev: u64, answered: Option<TerminalStatus>) {
        // The terminal's status now (read before the service lock: the
        // engine calls the decorator under its own lock).
        let reported = self.engine.terminal(t.as_str()).and_then(|t| t.status);
        // The terminal's agent process is a client of a connected server:
        // the server follows a switch a picker makes, and every keyed send
        // corrects one it does not (03.03 §2.1).
        let link = self.inner.lock().unwrap().links.get(t).and_then(|(_, l, _)| l.clone()).filter(|l| l.client);
        let served = link.is_some_and(|l| self.attach.with_facts(&l.home, |_| ()).is_some());
        let mut inner = self.inner.lock().unwrap();
        let now = inner.writes.get(t).map(OwnWrite::mark).unwrap_or_default();
        if begun.overlaps_keys(&now) {
            return;
        }
        let own = begun.writing || begun != now;
        let state = if own { without_own_text(state) } else { state };
        // A session check stands while the reads come without a gap; a menu
        // or picker in the terminal (`/resume`'s picker switches between
        // sessions the process already holds) or a read after a gap ends
        // it: the session is unclear (`verify::Checked`). Not on a server
        // path.
        if !served {
            let picker = !own && matches!(state, ScreenState::Menu { .. });
            let seen = !matches!(state, ScreenState::Unknown { why } if why == "read_failed");
            if let Some(unclear) = inner.checked.get_mut(t).and_then(|c| c.read(Instant::now(), picker, seen).then(|| c.unclear())) {
                info!(terminal = %t, picker, "the session check no longer stands");
                if let Some(b) = inner.bindings.get_mut(t) {
                    b.moved = Some(unclear);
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
        // The countdown's end, steady while the request stays the same.
        let deadline = state.dialog().and_then(|d| d.ends).filter(|_| request.is_some()).map(|e| {
            let kept = prev.as_ref().filter(|p| p.request.as_ref().map(|(id, _)| id) == request.as_ref().map(|(id, _)| id)).and_then(|p| p.deadline);
            steady_deadline(kept, e.in_secs, SystemTime::now())
        });
        if prev.as_ref().map(|p| p.state.word()) != Some(state.word()) {
            debug!(terminal = %t, screen = state.word(), "agent screen");
        }
        let answered = answered
            .or_else(|| prev.as_ref().and_then(|p| p.answered.clone()))
            .filter(|a| reported.as_ref() == Some(a) && matches!(state, ScreenState::Input { .. }));
        inner.screens.insert(t.clone(), ScreenObs { state, status, at: Instant::now(), record_rev, follow_ups, request, deadline, answered });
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
                    // A standing check that tells held sessions apart is read
                    // for whether or not anyone watches (it lasts only while
                    // the reads come); its record's revision when at hand.
                    let checking = inner.checked.get(&t).is_some_and(|k| k.tells_apart() && k.read_at.is_some());
                    let r = c.reader.as_ref().and_then(|r| r.try_lock().ok());
                    let watched = r.as_ref().is_some_and(|r| r.watches.iter().any(|(w, _)| !w.is_closed()));
                    if !watched && !checking {
                        return None;
                    }
                    let rev = r.as_ref().and_then(|r| r.follower.as_ref()).map_or(0, |f| f.projection().revision());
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
                let checking = inner.checked.get(&t).is_some_and(|c| c.tells_apart() && c.read_at.is_some());
                due(inner.screens.get(&t), status.as_deref(), rev, held, checking)
            };
            if is_due {
                due_list.push(Due { t, session: rt.session, native, reader: def.screen.expect("filtered"), token, status, rev });
            }
        }
        let mut set = tokio::task::JoinSet::new();
        for d in due_list {
            let this = self.clone();
            set.spawn(async move {
                // A read that fails counts from when it began, as one that
                // succeeds does.
                let begun = this.write_mark(&d.t);
                match this.read_screen(&d.t, &d.session, &d.native, d.reader).await {
                    Ok((state, begun)) => this.observe(&d.t, d.token.as_ref(), state, begun, d.status, d.rev),
                    Err(e) => {
                        debug!(terminal = %d.t, error = %e, "screen read failed");
                        this.observe(&d.t, d.token.as_ref(), ScreenState::Unknown { why: "read_failed" }, begun, d.status, d.rev);
                    }
                }
            });
        }
        while set.join_next().await.is_some() {}
    }

    /// Before a new watch's snapshot: reads the bound terminal's screen
    /// when the last read is missing or was made under another status (a
    /// conversation nobody watched has no background reads but those of a
    /// standing session check).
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

    /// A message sent anyway over an overlay with a dismiss key, to a bound
    /// session (`prompt.submit`, [`Bound`]) or to a launch (`launch.send`,
    /// keys as the launch types them): the key pressed, then the screen
    /// read every [`DISMISS_EVERY`] until it shows the empty input box, at
    /// most [`DISMISS_WAIT`] (agy's survey gives it back in about 110 ms).
    /// Refused when it does not come back (`menu_open`, not to be
    /// overridden: the key was pressed and nothing else typed).
    pub(super) async fn dismiss_overlay(&self, at: &impl Answering, key: &'static str) -> Result<(), ApiError> {
        at.input(self, AgentInput::Key { key }).await?;
        let deadline = Instant::now() + DISMISS_WAIT;
        loop {
            tokio::time::sleep(DISMISS_EVERY).await;
            if matches!(at.read(self).await, Ok(ScreenState::Input { input: InputBox::Empty })) {
                debug!(terminal = %at.terminal(), key, "overlay dismissed before a message sent anyway");
                return Ok(());
            }
            if Instant::now() >= deadline {
                info!(terminal = %at.terminal(), key, "the overlay's dismiss key gave no empty input box; the message was not typed");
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
    /// error is `outcome_unknown` (the box may hold the texts). No read
    /// records the box while it holds the taken-back text (the composer
    /// stays on: [`Self::own_keys`]).
    pub async fn take_back(&self, adm: &Admitted) -> Result<EditQueuedResult, ApiError> {
        self.own_keys(adm, self.take_back_keys(adm), |_| false).await
    }

    /// Yahui's own keys into a session's terminal under its write gate (an
    /// answer, a take-back): no screen read of the terminal is recorded
    /// while they go ([`Quiet`]: neither one made meanwhile nor one begun
    /// before and recorded after), so what they show for a moment (a
    /// dialog opened, moved or half answered, the taken-back text in the
    /// box) is never published; their own reads still check each step.
    /// Once they have ended, whatever the outcome, one read is made and
    /// recorded, the first, still under the gate: a dialog that went is
    /// gone from the live state before the gate opens, one that stayed is
    /// published again. `answered`: the keys answered a dialog (an
    /// answer's keys were pressed); then the backend's status as they end
    /// is that dialog's report, and while it stands and the reads show
    /// the input box, its `blocked` is no prompt the agent waits at
    /// ([`ScreenObs::answered`]): the backend may report the dialog gone
    /// only a moment after the read that shows it gone.
    async fn own_keys<T>(&self, adm: &Admitted, keys: impl std::future::Future<Output = T>, answered: impl FnOnce(&T) -> bool) -> T {
        let quiet = Quiet::mark(self, &adm.terminal);
        let out = keys.await;
        let reported = if answered(&out) { self.engine.terminal(adm.terminal.as_str()).and_then(|t| t.status) } else { None };
        drop(quiet);
        if let Some(reader) = adm.reader {
            if let Ok((state, begun)) = self.read_screen(&adm.terminal, &adm.session, &adm.native, reader).await {
                self.observe_answered(&adm.terminal, Some(&adm.token), state, begun, None, 0, reported);
            }
        }
        out
    }

    /// The take-back's keys and reads ([`Self::take_back`]).
    async fn take_back_keys(&self, adm: &Admitted) -> Result<EditQueuedResult, ApiError> {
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
            let (state, _) = self.read_screen(&adm.terminal, &adm.session, &adm.native, reader).await.map_err(|e| unknown(&e.message))?;
            match state {
                ScreenState::Input { input: InputBox::Empty } => return Ok(EditQueuedResult { taken }),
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
    /// ([`Self::press_row`]), a key ([`Self::press_key`]). An option chosen
    /// in the terminal only (`in_terminal`) is refused
    /// `answer_in_terminal`, nothing pressed. Whatever the screen does not
    /// confirm presses nothing more; a key that answers goes only after a
    /// read right before it ([`Self::recheck`]).
    pub(super) async fn carry_out(&self, t: &impl Answering, d: Dialog, i: usize) -> Result<AnswerResult, ApiError> {
        if d.options[i].in_terminal {
            return Err(not_sent(NotSentReason::AnswerInTerminal, None, "this option is chosen in the terminal"));
        }
        match d.options[i].act {
            scr::OptionAct::Row => self.press_row(t, d, i).await,
            scr::OptionAct::Key(k) => self.press_key(t, &d, k).await,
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
    /// it for a key option (a key can act on the row under the cursor).
    /// Another dialog is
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
    /// `outcome_unknown`. No read of the terminal is recorded from the
    /// first read to the end, whatever its keys show meanwhile; the read
    /// after it is ([`Self::own_keys`]). Codex's queued questions whose turn
    /// ended, as the record says ([`lapsed_queue`]), are answered by a
    /// message instead ([`Self::answer_by_message`]), or put away
    /// ([`Self::dismiss`]).
    pub async fn answer(self: &Arc<Self>, adm: &Admitted) -> Result<AnswerResult, ApiError> {
        let ans = adm.answer.as_ref().expect("an answer");
        if self.lapsed_is(adm, &ans.request_id) {
            if ans.option_id.as_str() == DISMISS_OPTION {
                return self.dismiss(adm);
            }
            return self.answer_by_message(adm).await;
        }
        self.own_keys(adm, self.answer_keys(adm), |r| matches!(r, Ok(a) if a.outcome == AnswerOutcome::Sent)).await
    }

    /// The record of `adm`'s terminal gives Codex's queued questions whose
    /// turn ended as request `id`, not put away ([`lapsed_offered`]).
    fn lapsed_is(&self, adm: &Admitted, id: &RequestId) -> bool {
        let dismissed = self.inner.lock().unwrap().dismissed.get(&adm.conversation).cloned();
        self.with_record(&adm.terminal, |p| p.and_then(|p| lapsed_offered(adm.token.as_str(), p, dismissed.as_ref(), &self.queue_gone(&adm.terminal, p))).is_some_and(|r| r.id == *id))
    }

    /// The questions known to have left Codex's queue in the current turn
    /// of `terminal`'s conversation ([`QueueSeen`]).
    fn queue_gone(&self, terminal: &TerminalId, record: &yahui_agents::Projection) -> Vec<QuestionId> {
        self.inner.lock().unwrap().queues.get(terminal).map(|s| s.gone(record).to_vec()).unwrap_or_default()
    }

    /// Puts away Codex's queued questions whose turn ended (the `dismiss`
    /// option of [`lapsed_queue`]'s request, alone, with no answers): nothing
    /// is typed or pressed; the conversation's current turn is marked
    /// ([`Dismissed`], written to the state directory) and the request is no
    /// longer offered, to any device, until a later turn ([`lapsed_offered`]).
    /// Nothing is added to the conversation's items.
    fn dismiss(&self, adm: &Admitted) -> Result<AnswerResult, ApiError> {
        let ans = adm.answer.as_ref().expect("an answer");
        if !ans.answers.is_empty() || ans.text.is_some() {
            return Err(not_sent(NotSentReason::OptionGone, None, "this option takes no answers"));
        }
        let turn = self
            .with_record(&adm.terminal, |p| p.and_then(|p| p.current_turn_id().cloned()))
            .ok_or_else(|| not_sent(NotSentReason::RequestGone, None, "the agent's record is not read"))?;
        info!(terminal = %adm.terminal, conversation = %adm.conversation, request = %ans.request_id, turn = %turn, "lapsed questions dismissed");
        self.inner.lock().unwrap().dismissed.insert(adm.conversation.clone(), turn);
        self.save_dismissed();
        Ok(sent(true))
    }

    /// Writes the dismissed lapsed requests ([`Dismissed`]; atomically; a
    /// failed write is logged, they stay in memory).
    pub(super) fn save_dismissed(&self) {
        let Some(file) = self.cfg.dismissed_file.as_ref() else { return };
        let mut list: Vec<Dismissed> = self.inner.lock().unwrap().dismissed.iter().map(|(c, t)| Dismissed { conversation_id: c.clone(), turn_id: t.clone() }).collect();
        list.sort_by(|a, b| a.conversation_id.as_str().cmp(b.conversation_id.as_str()));
        if let Err(e) = crate::store::write_atomic(file, &serde_json::to_vec(&list).unwrap_or_default()) {
            warn!(error = %e, "the dismissed requests were not written");
        }
    }

    /// Answers Codex's queued questions whose turn ended ([`lapsed_queue`]:
    /// Codex dropped them, so no key answers them) with one ordinary message
    /// that carries the answers ([`lapsed_reply`], checked before anything
    /// is typed), sent the way a prompt is ([`AgentService::deliver_prompt`]:
    /// the screen checked, the text, the check before the submit key; its
    /// refusals as they are: a draft, a dialog, a menu, a screen not
    /// recognised). Codex's panel still on the screen while the record says
    /// the turn ended is a screen that does not match the record: refused
    /// `answer_in_terminal` (as the walk refuses a panel that does not show
    /// the record's questions), nothing typed. Confirmed when the record
    /// shows the message (the request has left: the next turn began) within
    /// [`RECORD_WAIT`].
    async fn answer_by_message(self: &Arc<Self>, adm: &Admitted) -> Result<AnswerResult, ApiError> {
        let ans = adm.answer.as_ref().expect("an answer");
        let input = adm.def.input.expect("admitted with input");
        let reader = adm.reader.expect("admitted with a screen reader");
        let text = self
            .with_record(&adm.terminal, |p| p.map(|p| lapsed_reply(p, ans, &self.queue_gone(&adm.terminal, p))))
            .ok_or_else(|| not_sent(NotSentReason::RequestGone, None, "the agent's record is not read"))??;
        let text = yahui_agents::input::prepare_prompt(input, &text)
            .map_err(|r| refusal(ApiErrorCode::Unknown("invalid_input".into()), &r.word(), "the answers cannot be typed as a message"))?;
        if let Ok((ScreenState::Dialog { dialog }, _)) = self.read_screen(&adm.terminal, &adm.session, &adm.native, reader).await {
            if dialog.opens_with.is_some() {
                return Err(not_sent(NotSentReason::AnswerInTerminal, None, "the screen shows the questions' panel while the record says their turn ended; nothing was typed"));
            }
        }
        let message = Admitted {
            runtime_epoch: adm.runtime_epoch.clone(),
            process: adm.process.clone(),
            terminal: adm.terminal.clone(),
            session: adm.session.clone(),
            native: adm.native.clone(),
            input: AgentInput::Prompt { text, submit_key: input.submit_key },
            images: Vec::new(),
            answer: None,
            reader: adm.reader,
            token: adm.token.clone(),
            setting: None,
            conversation: adm.conversation.clone(),
            def: adm.def,
            message: true,
            steer: false,
            edit: None,
            force: false,
            verify: false,
        };
        self.deliver_prompt(&message).await?;
        let deadline = Instant::now() + RECORD_WAIT;
        while Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(250)).await;
            if !self.lapsed_is(adm, &ans.request_id) {
                return Ok(sent(true));
            }
        }
        Ok(sent(false))
    }

    /// The answer's reads and keys ([`Self::answer`]).
    async fn answer_keys(&self, adm: &Admitted) -> Result<AnswerResult, ApiError> {
        let ans = adm.answer.as_ref().expect("an answer");
        let reader = adm.reader.expect("admitted with a screen reader");
        let token = adm.token.clone();
        let t = Bound(adm);
        let (state, _) = self
            .read_screen(&adm.terminal, &adm.session, &adm.native, reader)
            .await
            .map_err(|_| not_sent(NotSentReason::DialogUnreadable, None, "the terminal's screen could not be read"))?;
        // The question only the record shows, answered by a row's number.
        if let Some(req) = self.numbered_question(adm, &state).filter(|r| r.id == ans.request_id) {
            return self.answer_by_number(adm, req).await;
        }
        let d = match state {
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
        if queue_card(&d) {
            return self.answer_queue(adm, d).await;
        }
        // The option (or the answer's single choice for a question).
        let oid = ans
            .answers
            .first()
            .and_then(|a| a.option_ids.first())
            .map(|o| o.as_str().to_owned())
            .unwrap_or_else(|| ans.option_id.as_str().to_owned());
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

    /// The question only the record shows ([`record_question`]) as the screen
    /// just read (`state`, recorded in `shown`) and the record make it now,
    /// where the terminal's agent picks by number: `None` when the read shows
    /// something its reader knows or a box, or the record no such question.
    fn numbered_question(&self, adm: &Admitted, state: &ScreenState) -> Option<Request> {
        if !pickable(state) {
            return None;
        }
        let screen = {
            let inner = self.inner.lock().unwrap();
            let picks = inner.convs.values().any(|c| c.parent.is_none() && c.terminal.as_ref() == Some(&adm.terminal) && c.agent.picks_by_number);
            inner.shown.get(&adm.native).filter(|_| picks).cloned()?
        };
        self.with_record(&adm.terminal, |p| record_question(adm.token.as_str(), p?, Some(&screen)))
    }

    /// Answers the question only the record shows by the chosen option's
    /// number key (`req`: the request as the read just now made it). Refused
    /// before any key: a question answered in the terminal (the rows do not
    /// match), an option it does not offer, text, or rows that changed by
    /// the read right before the key. After the key the record decides:
    /// confirmed when the call's answer is the option chosen; another
    /// answer (a wrong row taken) is `sent`, not confirmed, `answer_differs`;
    /// none within [`RECORD_WAIT`] is `sent`, not confirmed.
    async fn answer_by_number(&self, adm: &Admitted, req: Request) -> Result<AnswerResult, ApiError> {
        let ans = adm.answer.as_ref().expect("an answer");
        if req.unavailable.is_some() {
            return Err(not_sent(NotSentReason::AnswerInTerminal, None, "this question is answered in the terminal"));
        }
        let oid = ans.answers.first().and_then(|a| a.option_ids.first()).unwrap_or(&ans.option_id).clone();
        let Some(i) = req.options.iter().position(|o| o.id == oid) else {
            return Err(not_sent(NotSentReason::OptionGone, None, "no such option on the question"));
        };
        if ans.text.as_deref().is_some_and(|t| !t.is_empty()) || ans.answers.iter().any(|a| a.text.is_some()) {
            return Err(not_sent(NotSentReason::TextUnsupported, None, "this question's typed answer is given in the terminal"));
        }
        let label = req.options[i].label.clone();
        let (Some(key), Some(call)) = (scr::number_key(i + 1), req.tool_call.clone()) else {
            return Err(not_sent(NotSentReason::AnswerInTerminal, None, "this option has no number key"));
        };
        // The read right before the key: the same question, its rows still
        // matched.
        tokio::time::sleep(KEY_SETTLE).await;
        let reader = adm.reader.expect("admitted with a screen reader");
        let (state, _) = self
            .read_screen(&adm.terminal, &adm.session, &adm.native, reader)
            .await
            .map_err(|_| not_sent(NotSentReason::DialogUnreadable, None, "the screen could not be read before the key; nothing was pressed"))?;
        match self.numbered_question(adm, &state) {
            Some(now) if now.id == req.id && now.unavailable.is_none() => {}
            Some(now) if now.id == req.id => return Err(not_sent(NotSentReason::SelectionNotConfirmed, None, "the numbered rows changed before the key; nothing was pressed")),
            _ => return Err(not_sent(NotSentReason::RequestGone, None, "the question is no longer shown; nothing was pressed")),
        }
        debug!(terminal = %adm.terminal, key, "answer by a row's number");
        Bound(adm).input(self, AgentInput::Key { key }).await?;
        let deadline = Instant::now() + RECORD_WAIT;
        while Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(250)).await;
            match self.with_record(&adm.terminal, |p| p.and_then(|p| recorded_choice(p, &call))) {
                Some(got) if got.iter().map(|g| scr::squash(g)).eq([scr::squash(&label)]) => return Ok(sent(true)),
                Some(got) => {
                    warn!(terminal = %adm.terminal, chosen = %oid, recorded = got.len(), "answer by a row's number: the record shows another answer");
                    return Ok(AnswerResult { outcome: AnswerOutcome::Sent, reason: Some(NotSentReason::AnswerDiffers), current_request_id: None, confirmed: Some(false) });
                }
                None => {}
            }
        }
        Ok(sent(false))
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

    /// Answers Codex's queued questions, one or several (its panel, `d` the
    /// request, checked answerable) with the submit option and one answer per
    /// question (the record's: [`queued`]). Text needs a runtime that
    /// pastes and is checked as a prompt's is before any key; a
    /// [`scr::codex::QueueWalk`] does the keys, one answer per Enter.
    async fn answer_queue(&self, adm: &Admitted, d: Dialog) -> Result<AnswerResult, ApiError> {
        let ans = adm.answer.as_ref().expect("an answer");
        if ans.option_id.as_str() != SUBMIT_OPTION {
            return Err(not_sent(NotSentReason::OptionGone, None, "these questions are answered together, with the submit option"));
        }
        let questions = self.with_record(&adm.terminal, |p| queued(&d, p));
        let paste = self.engine.locate(IdKind::Terminal, adm.terminal.as_str()).is_some_and(|(rt, _)| rt.capabilities.iter().any(|k| k == crate::backend::AGENT_PASTE_CAPABILITY));
        let mut answers = ans.answers.clone();
        for a in answers.iter_mut() {
            if let Some(t) = a.text.as_deref().filter(|t| !t.is_empty()) {
                if !paste {
                    return Err(not_sent(NotSentReason::TextUnsupported, None, "this terminal cannot paste the answer's text; answer in the terminal"));
                }
                let t = scr::answer_text(t).map_err(|r| refusal(ApiErrorCode::Unknown("invalid_input".into()), &r.word(), "the answer's text cannot be typed"))?;
                a.text = Some(t);
            }
        }
        let walk = scr::codex::QueueWalk::answer(&d, &questions, &answers).map_err(|(r, m)| not_sent(r, None, m))?;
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
    /// (`answer_in_terminal`: the dialog may hold choices, never sent).
    async fn answer_walk(&self, t: &impl Answering, mut walk: Box<dyn scr::Walk>, d: Dialog) -> Result<AnswerResult, ApiError> {
        let mut state = ScreenState::Dialog { dialog: d };
        let mut moved = Instant::now();
        loop {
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
                scr::Move::Sends(k) => {
                    // One answer of several: the walk goes on to the next.
                    debug!(terminal = %t.terminal(), key = k, "answer walk: sends one");
                    if t.input(self, AgentInput::Key { key: k }).await.is_err() {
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
            }
            tokio::time::sleep(KEY_SETTLE).await;
            // A failed read is read again until the step's wait is over.
            if let Ok(s) = t.read(self).await {
                state = s;
            }
        }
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
/// same for both ([`AgentService::carry_out`]), and so is the key that
/// takes an overlay away before a message sent anyway
/// ([`AgentService::dismiss_overlay`]: `prompt.submit`, `launch.send`).
pub(super) trait Answering: Sync {
    fn terminal(&self) -> &TerminalId;
    /// Types one input into the terminal.
    fn input(&self, svc: &AgentService, input: AgentInput) -> impl std::future::Future<Output = Result<(), ApiError>> + Send;
    /// One read of the screen as the answer's reader reads it (a
    /// session's read is recorded, unless it overlaps Yahui's own keys:
    /// an answer's never is, [`AgentService::answer`]).
    fn read(&self, svc: &AgentService) -> impl std::future::Future<Output = Result<ScreenState, ApiError>> + Send;
    /// The id of the request dialog `d` is.
    fn request_id(&self, d: &Dialog) -> RequestId;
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
}

#[cfg(test)]
mod tests {
    use super::*;

    fn obs(state: ScreenState, status: &str, ago: Duration) -> ScreenObs {
        ScreenObs { state, status: Some(status.into()), at: Instant::now() - ago, record_rev: 1, follow_ups: 0, request: None, deadline: None, answered: None }
    }
    const DRAFT: ScreenState = ScreenState::Input { input: InputBox::Draft };
    const EMPTY: ScreenState = ScreenState::Input { input: InputBox::Empty };

    /// Reads of 29, 28 and 27 s, each a little late, keep the first
    /// deadline; a countdown that starts again (a key in the terminal)
    /// moves it.
    #[test]
    fn a_countdowns_deadline_is_steady_over_jittering_reads_and_moved_by_a_restart() {
        let t0 = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        let first = steady_deadline(None, 29, t0);
        assert_eq!(first, t0 + Duration::from_secs(29));
        let ms = Duration::from_millis;
        assert_eq!(steady_deadline(Some(first), 28, t0 + ms(1_900)), first);
        assert_eq!(steady_deadline(Some(first), 27, t0 + ms(2_400)), first);
        assert_eq!(steady_deadline(Some(first), 29, t0 + ms(300)), first);
        let restarted = steady_deadline(Some(first), 30, t0 + ms(5_000));
        assert_eq!(restarted, t0 + ms(35_000));
        assert_eq!(steady_deadline(Some(restarted), 29, t0 + ms(6_200)), restarted);
    }

    fn omp_countdown(name: &str) -> Dialog {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../yahui-agents/tests/fixtures/screens/omp").join(format!("{name}.txt"));
        match scr::pi::read_omp(&scr::Screen::from_text(&std::fs::read_to_string(p).unwrap())) {
            ScreenState::Dialog { dialog } => dialog,
            other => panic!("{other:?}"),
        }
    }

    /// omp's form that counts down is the request the form is without it,
    /// with the option it takes at the end as `default_option` (one of its
    /// question's options); its id does not move with the seconds.
    #[test]
    fn omps_counting_form_is_its_request_with_a_default_option() {
        let plain = omp_countdown("ask-timeout-none");
        let at14 = omp_countdown("ask-timeout-14s");
        let at11 = omp_countdown("ask-timeout-11s");
        assert_eq!(request_id("tok", &at14), request_id("tok", &plain));
        assert_eq!(request_id("tok", &at11), request_id("tok", &plain));
        let without = request_of(RequestId::from("rq_1"), "now", &plain, None);
        let with = request_of(RequestId::from("rq_1"), "now", &at14, None);
        assert_eq!(without.answer_by, Some(AnswerBy::Questions));
        assert_eq!(without.default_option, None);
        let square = with.questions[0].options.iter().find(|o| o.label == "Square (recommended)").map(|o| o.id.clone());
        assert_eq!(with.default_option, square);
        assert!(square.is_some());
        assert_eq!(Request { default_option: None, ..with }, without);
    }

    /// omp 19.8.12's form of several questions (one field open at a time,
    /// the others drawn as summaries): one read-only request whose
    /// questions are the form's, each with its own options, and no option
    /// of its own. Before, it was one question with the first's text and
    /// every question's options, under an id that moved with the open field.
    #[test]
    fn omps_form_of_several_questions_is_one_read_only_request_of_every_question() {
        let first = omp_countdown("ask-fields-first-open");
        let last = omp_countdown("ask-fields-last-open");
        assert_eq!(request_id("tok", &first), request_id("tok", &last));
        for d in [&first, &last] {
            let req = request_of(request_id("tok", d), "now", d, None);
            assert_eq!((req.unavailable, req.unavailable_detail.as_deref()), (Some(UnavailableReason::AnswerInTerminal), Some("multiple_questions")));
            assert_eq!((req.answer_by, req.options.len()), (None, 0));
            let qs: Vec<(&str, Vec<&str>)> = req.questions.iter().map(|q| (q.text.as_str(), q.options.iter().map(|o| o.label.as_str()).collect())).collect();
            assert_eq!(qs, [("Choose a fruit", vec!["Apple", "Pear"]), ("Choose a drink", vec!["Tea", "Coffee"]), ("Choose a seat", vec!["Window", "Aisle"])]);
        }
    }

    /// omp 19.8.12's tool approval: a permission request for the command,
    /// answered by one of its three rows.
    #[test]
    fn omps_tool_approval_is_a_permission_request() {
        let d = omp_countdown("tool-approval");
        let req = request_of(request_id("tok", &d), "now", &d, None);
        assert_eq!((req.kind, req.title.as_deref()), (RequestKind::Permission, Some("Allow tool: bash")));
        assert_eq!(req.subject.as_ref().and_then(|s| s.command.as_deref()), Some("ls -1"));
        let options: Vec<(&str, &str, OptionKind)> = req.options.iter().map(|o| (o.id.as_str(), o.label.as_str(), o.kind.clone())).collect();
        assert_eq!(options, [("o1", "Approve", OptionKind::AllowOnce), ("o2", "Approve bash for this session", OptionKind::AllowAlways), ("o3", "Deny", OptionKind::RejectOnce)]);
        assert_eq!((req.unavailable, req.answer_by, req.message), (None, None, None));
    }

    /// A Claude Code record whose one message opens `calls` (id, tool, input)
    /// at once, none of them answered.
    fn open_calls(calls: &[(&str, &str, serde_json::Value)]) -> (tempfile::TempDir, yahui_agents::Follower) {
        use serde_json::json;
        let ts = "2026-01-01T00:00:00.000Z";
        let content: Vec<_> = calls.iter().map(|(id, name, input)| json!({"type": "tool_use", "id": id, "name": name, "input": input})).collect();
        let lines = [
            json!({"type": "user", "uuid": "u1", "sessionId": "s1", "timestamp": ts, "cwd": "/w", "origin": {"kind": "human"},
                   "message": {"role": "user", "content": "Invented: do these at once"}}),
            json!({"type": "assistant", "uuid": "a1", "parentUuid": "u1", "sessionId": "s1", "timestamp": ts,
                   "message": {"id": "msg-1", "model": "model-x", "role": "assistant", "stop_reason": "tool_use", "content": content}}),
        ];
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("0199a0a0-0000-7000-8000-00000000000d.jsonl");
        std::fs::write(&path, lines.iter().map(|l| l.to_string()).collect::<Vec<_>>().join("\n") + "\n").unwrap();
        let f = yahui_agents::read_all(&path, yahui_agents::claude::factory).unwrap();
        (dir, f)
    }

    fn item_of(f: &yahui_agents::Follower, call: &str) -> ItemId {
        f.projection()
            .items_in_order()
            .into_iter()
            .find_map(|i| matches!(&i.body, ItemBody::ToolCall(t) if t.call_id == call).then(|| i.id.clone()))
            .unwrap_or_else(|| panic!("no call {call}"))
    }

    fn ask(text: &str) -> serde_json::Value {
        serde_json::json!({"questions": [{"question": text, "header": "Pick", "multiSelect": false,
            "options": [{"label": "One", "description": "Invented."}, {"label": "Two", "description": "Invented."}]}]})
    }

    /// A permission is about the open call that runs its command, never the
    /// question asked beside it (Claude Code's Bash and AskUserQuestion in
    /// one message: the Bash prompt shows first, observed with 2.1.332).
    /// Before: the latest open call, the question.
    #[test]
    fn a_permission_is_about_the_call_that_runs_its_command() {
        let (_d, f) = open_calls(&[
            ("toolu_touch", "Bash", serde_json::json!({"command": "sleep 20 && touch done.txt", "description": "Invented"})),
            ("toolu_ls", "Bash", serde_json::json!({"command": "ls", "description": "Invented"})),
            ("toolu_ask", "AskUserQuestion", ask("Continue?")),
        ]);
        let d = claude_permission("permission-bash");
        let req = request_of(request_id("tok", &d), "now", &d, Some(f.projection()));
        assert_eq!(req.tool_call, Some(item_of(&f, "toolu_touch")));
    }

    /// A question is about the open question call that asks it: two calls
    /// are shown one form at a time, in call order (opencode 2.4.2, omp
    /// 19.8.12, observed). Before: the latest open call, the other question.
    #[test]
    fn a_question_is_about_the_call_that_asks_it() {
        let (_d, f) = open_calls(&[("toolu_car", "AskUserQuestion", ask("Pick a car")), ("toolu_boat", "AskUserQuestion", ask("Pick a boat"))]);
        let mut d = claude_permission("permission-bash");
        d.kind = DialogKind::Question;
        for (q, call) in [("Pick a car", "toolu_car"), ("Pick  a boat", "toolu_boat")] {
            d.question = Some(q.to_owned());
            assert_eq!(about(f.projection(), &d, None), Some(item_of(&f, call)), "{q}");
        }
        // A question no call asks: the latest open one, as before.
        d.question = Some("Pick a plane".to_owned());
        assert_eq!(about(f.projection(), &d, None), Some(item_of(&f, "toolu_boat")));
    }

    /// A sub-agent's permission in Claude Code's main view: the request says
    /// who asks (`requester`), and its title is the prompt's own.
    #[test]
    fn a_sub_agents_permission_says_who_asks() {
        let d = claude_permission("permission-bash-reason-child");
        let req = request_of(request_id("tok", &d), "now", &d, None);
        assert_eq!((req.title.as_deref(), req.requester.and_then(|r| r.name)), (Some("Bash command"), Some("general-purpose".to_owned())));
    }

    #[test]
    fn a_draft_is_read_again_until_it_is_gone() {
        // Nothing else changes when the draft is deleted in the terminal.
        assert!(!due(Some(&obs(DRAFT, "done", Duration::from_millis(100))), Some("done"), 1, false, false));
        assert!(due(Some(&obs(DRAFT, "done", DIALOG_EVERY)), Some("done"), 1, false, false));
        assert!(due(Some(&obs(DRAFT, "idle", DIALOG_EVERY)), Some("idle"), 1, false, false));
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
        fill_collapsed(&mut d, Some(f.projection()), &[]);
        assert_eq!(d.question.as_deref(), Some("Which color?"));
        // Codex's "Other" last, as the opened editor shows it: a typed answer.
        assert_eq!(d.options.iter().map(|o| o.label.as_str()).collect::<Vec<_>>(), ["Red", "Green", "Other"]);
        assert_eq!(d.options.iter().map(|o| o.takes_text).collect::<Vec<_>>(), [false, false, true]);
        assert!(d.answerable());
        // Another question: another request.
        assert_ne!(d.fingerprint(), before);
        // One queued question is the queue card too: the submit option and
        // one answer for its question, its ids made of its call's.
        let req = request_of(RequestId::from("rq_1"), "now", &d, Some(f.projection()));
        assert_eq!(req.kind, RequestKind::Question);
        assert_eq!((req.unavailable, req.answer_by.clone()), (None, Some(AnswerBy::Questions)));
        assert_eq!(req.options.iter().map(|o| (o.id.as_str(), o.kind.clone())).collect::<Vec<_>>(), [("submit", OptionKind::Submit)]);
        let [q] = req.questions.as_slice() else { panic!("{req:?}") };
        assert_eq!((q.text.as_str(), q.allows_text), ("Which color?", Some(true)));
        assert!(q.id.as_str().starts_with("t:call_9/"), "{q:?}");
        assert_eq!(q.options.iter().map(|o| o.id.to_string()).collect::<Vec<_>>(), [format!("{}.o1", q.id), format!("{}.o2", q.id)]);
        assert_eq!(req.tool_call.as_ref().map(|i| i.as_str()), Some("t:call_9"));
    }

    #[test]
    fn a_collapsed_questions_other_takes_text_typed_from_yahui() {
        // The card takes typed text (03.03 §9: `types_text`), one question
        // queued or several: "Other", or the field of one without options.
        let (_d, f) = async_record(false);
        let mut d = collapsed(1);
        fill_collapsed(&mut d, Some(f.projection()), &[]);
        let req = request_of(RequestId::from("rq_1"), "now", &d, Some(f.projection()));
        assert_eq!((req.types_text, req.questions[0].allows_text), (Some(true), Some(true)));
        let (_d2, f2) = async_record(true);
        let mut two = collapsed(2);
        fill_collapsed(&mut two, Some(f2.projection()), &[]);
        let req = request_of(RequestId::from("rq_2"), "now", &two, Some(f2.projection()));
        assert_eq!((req.types_text, req.questions.iter().map(|q| q.allows_text).collect::<Vec<_>>()), (Some(true), vec![Some(true), Some(true)]));
        // A question without options queued alone: typed in the terminal.
        let (_d3, f3) = async_calls(&[("call_1", r#"[{"title":"Any title?"}]"#)], &[]);
        let mut lone = collapsed(1);
        fill_collapsed(&mut lone, Some(f3.projection()), &[]);
        let req = request_of(RequestId::from("rq_3"), "now", &lone, Some(f3.projection()));
        assert_eq!((lone.question.as_deref(), lone.answer_in_terminal), (Some("Any title?"), Some("no_options")));
        assert_eq!((req.unavailable, req.unavailable_detail.as_deref(), req.answer_by, req.types_text), (Some(UnavailableReason::AnswerInTerminal), Some("no_options"), None, None));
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

    /// The panel counts fewer than the record's pending questions (one
    /// skipped in the terminal, any one, or an answer not recorded yet):
    /// which ones Codex holds is not known, so the card lists none and is
    /// answered in the terminal, under the turn's id. Before: the last ones
    /// the panel counts were listed (the skipped one in place of a held one).
    #[test]
    fn a_collapsed_panel_counting_fewer_than_the_record_is_read_only() {
        let first = r#"[{"title":"Which color?","options":["Red","Green"]}]"#;
        let second = r#"[{"title":"Which size?","options":["Small","Large"]}]"#;
        let (_d, f) = async_calls(&[("call_1", first), ("call_2", second)], &[]);
        assert_eq!(pending_async(f.projection()).len(), 2);
        let mut both = collapsed(2);
        fill_collapsed(&mut both, Some(f.projection()), &[]);
        let mut d = collapsed(1);
        fill_collapsed(&mut d, Some(f.projection()), &[]);
        assert_eq!((d.question.as_deref(), d.answer_in_terminal), (None, Some("question_not_in_record")));
        let req = request_of(request_id("tok", &d), "now", &d, Some(f.projection()));
        assert_eq!((req.unavailable, req.unavailable_detail.as_deref(), req.questions.len(), req.answer_by), (Some(UnavailableReason::AnswerInTerminal), Some("question_not_in_record"), 0, None));
        assert_eq!(req.id, request_id("tok", &both));
        // Answered earlier in the turn: not pending, the next one is shown.
        let (_d, f) = async_calls(&[("call_1", first), ("call_2", second)], &[("call_1", 0, "Which color?", "Red")]);
        assert_eq!(pending_async(f.projection()).len(), 1);
        let mut d = collapsed(1);
        fill_collapsed(&mut d, Some(f.projection()), &[]);
        assert_eq!((d.question.as_deref(), d.answer_in_terminal), (Some("Which size?"), None));
        // The same question asked twice: two questions, two pending.
        let (_d, f) = async_calls(&[("call_1", first), ("call_2", first)], &[]);
        let mut d = collapsed(2);
        fill_collapsed(&mut d, Some(f.projection()), &[]);
        assert_eq!((d.question.as_deref(), d.answer_in_terminal), (Some("Which color?"), None));
        let req = request_of(RequestId::from("rq_3"), "now", &d, Some(f.projection()));
        assert_eq!(req.questions.len(), 2);
        // The same question in two calls: two questions, two ids.
        assert_ne!(req.questions[0].id, req.questions[1].id);
        // Three pending in the record, two on the screen: none listed; the
        // one known gone left out: the two left.
        let (_d, f) = async_calls(&[("call_1", first), ("call_2", second), ("call_3", first)], &[]);
        let mut d = collapsed(2);
        fill_collapsed(&mut d, Some(f.projection()), &[]);
        assert!(request_of(RequestId::from("rq_4"), "now", &d, Some(f.projection())).questions.is_empty());
        let mut d = collapsed(2);
        fill_collapsed(&mut d, Some(f.projection()), &[QuestionId::from("t:call_2/q0")]);
        let req = request_of(RequestId::from("rq_4"), "now", &d, Some(f.projection()));
        assert_eq!(req.questions.iter().map(|q| q.id.as_str()).collect::<Vec<_>>(), ["t:call_1/q0", "t:call_3/q0"]);
    }

    /// A screen of the test session `v177-skip-*` (Codex 0.177.3: three
    /// queued questions in one call; the second, then the last skipped in
    /// the terminal).
    fn skip_screen(name: &str) -> Dialog {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../yahui-agents/tests/fixtures/screens/codex").join(format!("v177-skip-{name}.txt"));
        match scr::codex::read(&scr::Screen::from_text(&std::fs::read_to_string(p).unwrap())) {
            ScreenState::Dialog { dialog } => dialog,
            other => panic!("{name}: {other:?}"),
        }
    }

    const SKIP_QS: &str = r#"[{"title":"Which colour for the test badge?","options":["Red","Blue"]},{"title":"Which shape for the test badge?","options":["Circle","Square"]},{"title":"Which size for the test badge?","options":["Small","Large"]}]"#;

    /// A skip in the terminal (⌃], nothing recorded) seen from the editor's
    /// pages Yahui read meanwhile: "2 of 2" (size) and "1 of 2" (colour)
    /// leave shape out; then the last one skipped, colour alone leaves size
    /// out. The panel's card lists exactly the questions Codex holds, under
    /// one id, read-only while the pages seen do not tell; after the turn
    /// ended the skipped ones stay off the lapsed card. Before: the card
    /// listed shape and size, then size, and the lapsed card all three.
    #[test]
    fn queued_questions_skipped_in_the_terminal_leave_the_card() {
        use serde_json::json;
        let (dir, f) = async_calls(&[("call_c", SKIP_QS)], &[]);
        let p = f.projection();
        let texts = |d: &Dialog, p: &yahui_agents::Projection| request_of(request_id("tok", d), "now", d, Some(p)).questions.iter().map(|q| q.text.clone()).collect::<Vec<_>>();
        let mut seen = QueueSeen::default();
        let mut three = skip_screen("collapsed2");
        three.progress = Some("3 questions".into());
        seen.saw(&three, p);
        fill_collapsed(&mut three, Some(p), seen.gone(p));
        let id = request_id("tok", &three);
        assert_eq!(texts(&three, p).len(), 3);
        // The user opens the editor, goes to the second page and skips it.
        for page in ["1of3", "2of3", "2of2"] {
            let d = skip_screen(page);
            assert!(editor_page(&d).is_some(), "{page}");
            seen.saw(&d, p);
        }
        assert!(seen.gone(p).is_empty(), "size at 2 of 2 alone does not say which of the two before it went");
        let mut card = skip_screen("collapsed2");
        fill_collapsed(&mut card, Some(p), seen.gone(p));
        let req = request_of(request_id("tok", &card), "now", &card, Some(p));
        assert_eq!((req.id.clone(), req.unavailable, req.unavailable_detail.as_deref(), req.questions.len()), (id.clone(), Some(UnavailableReason::AnswerInTerminal), Some("question_not_in_record"), 0));
        // Back to 1 of 2 (colour): shape went.
        seen.saw(&skip_screen("1of2"), p);
        assert_eq!(seen.gone(p), [QuestionId::from("t:call_c/q1")]);
        let mut card = skip_screen("collapsed2");
        seen.saw(&card, p);
        fill_collapsed(&mut card, Some(p), seen.gone(p));
        assert_eq!((request_id("tok", &card), texts(&card, p)), (id.clone(), vec!["Which colour for the test badge?".to_owned(), "Which size for the test badge?".to_owned()]));
        assert!(card.answerable());
        // The last one (size at 2 of 2) skipped: colour alone.
        seen.saw(&skip_screen("last-alone"), p);
        let mut card = skip_screen("collapsed1");
        seen.saw(&card, p);
        fill_collapsed(&mut card, Some(p), seen.gone(p));
        assert_eq!((request_id("tok", &card), texts(&card, p)), (id.clone(), vec!["Which colour for the test badge?".to_owned()]));
        // The turn ends: the lapsed card holds colour alone, under the same
        // id; what was not seen going is offered again.
        let path = dir.path().join("rollout-2026-01-01T00-00-00-0199a0a0-0000-7000-8000-000000000004.jsonl");
        let mut file = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
        std::io::Write::write_all(&mut file, format!("{}\n", json!({"timestamp": "2026-01-01T00:00:09.000Z", "type": "event_msg", "payload": {"type": "task_complete", "turn_id": "t1"}})).as_bytes()).unwrap();
        let ended = yahui_agents::read_all(&path, yahui_agents::codex::factory).unwrap();
        let e = ended.projection();
        let lapsed = lapsed_queue("tok", e, seen.gone(e)).expect("colour stays");
        assert_eq!((lapsed.id.clone(), lapsed.questions.iter().map(|q| q.text.as_str()).collect::<Vec<_>>()), (id.clone(), vec!["Which colour for the test badge?"]));
        assert_eq!(lapsed_queue("tok", e, &[]).map(|r| r.questions.len()), Some(3));
        // An answer naming a skipped question is refused.
        let shape = RequestAnswer { request_id: id, option_id: OptionId::from("submit"), text: None, answers: vec![AnswerItem { question_id: QuestionId::from("t:call_c/q1"), option_ids: vec![OptionId::from("t:call_c/q1.o1")], text: None }] };
        assert!(lapsed_reply(e, &shape, seen.gone(e)).is_err());
        assert!(lapsed_reply(e, &shape, &[]).is_ok());
    }

    /// What was learned is forgotten where the panel then counts more than
    /// it leaves (a question taken for gone is held), and in another turn.
    #[test]
    fn queued_questions_seen_gone_are_forgotten_when_the_panel_counts_them() {
        let (_d, f) = async_calls(&[("call_c", SKIP_QS)], &[]);
        let p = f.projection();
        let mut seen = QueueSeen::default();
        seen.saw(&skip_screen("2of2"), p);
        seen.saw(&skip_screen("1of2"), p);
        assert_eq!(seen.gone(p).len(), 1);
        let mut three = skip_screen("collapsed2");
        three.progress = Some("3 questions".into());
        seen.saw(&three, p);
        assert!(seen.gone(p).is_empty());
    }

    /// One request per turn's queue: its id stays while a question is added
    /// (a second call while the card is up, seen live with 0.177.3),
    /// answered or skipped, and after the turn ended; another turn's queue
    /// is another request. Before: the id was named by the last question,
    /// so a second call changed it (`request_changed` for the first card).
    #[test]
    fn queued_questions_of_one_turn_keep_one_request_id() {
        let first = r#"[{"title":"Which colour?","options":["Teal","Amber"]}]"#;
        let second = r#"[{"title":"Which shape?","options":["Circle","Square"]}]"#;
        let id = |calls: &[(&str, &str)], answered: &[(&str, usize, &str, &str)], n: u32| {
            let (_d, f) = async_calls(calls, answered);
            let mut d = collapsed(n);
            fill_collapsed(&mut d, Some(f.projection()), &[]);
            assert!(queue_card(&d), "{d:?}");
            request_id("tok", &d)
        };
        let one = id(&[("call_1", first)], &[], 1);
        assert_eq!(id(&[("call_1", first), ("call_2", second)], &[], 2), one, "a question added");
        assert_eq!(id(&[("call_1", first), ("call_2", second)], &[("call_1", 0, "Which colour?", "Amber")], 1), one, "one answered");
        assert_eq!(id(&[("call_1", first), ("call_2", second)], &[], 1), one, "one skipped (not known which)");
        assert_ne!(request_id("other", &{
            let (_d, f) = async_calls(&[("call_1", first)], &[]);
            let mut d = collapsed(1);
            fill_collapsed(&mut d, Some(f.projection()), &[]);
            d
        }), one, "another binding");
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
        fill_collapsed(&mut d, Some(f.projection()), &[]);
        let req = request_of(RequestId::from("rq_5"), "now", &d, Some(f.projection()));
        assert_eq!(req.tool_call.as_ref().map(|i| i.as_str()), Some("t:call_2"));
        // The turn ends with the question unanswered: nothing pending any more.
        lines.push(r("event_msg", json!({"type":"task_complete","turn_id":"t1","last_agent_message":"done"})));
        let (_d, f) = read(&lines);
        assert!(pending_async(f.projection()).is_empty());
        let mut d = collapsed(1);
        fill_collapsed(&mut d, Some(f.projection()), &[]);
        assert_eq!((d.question.as_deref(), d.answer_in_terminal), (None, Some("question_not_in_record")));
    }

    #[test]
    fn a_collapsed_question_is_filled_once_the_record_catches_up() {
        // Read before the record line is written: not filled, still a card.
        let mut d = collapsed(1);
        fill_collapsed(&mut d, None, &[]);
        assert_eq!(d.answer_in_terminal, Some("question_not_in_record"));
        // A dialog shown keeps the terminal read every DIALOG_EVERY (whatever
        // the status): the next read fills it.
        assert!(due(Some(&obs(ScreenState::Dialog { dialog: d }, "blocked", DIALOG_EVERY)), Some("blocked"), 1, false, false));
        let mut d = collapsed(1);
        assert!(due(Some(&obs(ScreenState::Dialog { dialog: d.clone() }, "working", DIALOG_EVERY)), Some("working"), 1, false, false));
        let (_d, f) = async_record(false);
        fill_collapsed(&mut d, Some(f.projection()), &[]);
        assert!(d.answerable());
    }

    #[test]
    fn a_collapsed_question_the_record_does_not_match_is_answered_in_the_terminal() {
        // The screen counts two, the record has one.
        let (_d, f) = async_record(false);
        let mut d = collapsed(2);
        fill_collapsed(&mut d, Some(f.projection()), &[]);
        assert_eq!(d.question, None);
        assert!(!d.answerable());
        // No record at all.
        let mut d = collapsed(1);
        fill_collapsed(&mut d, None, &[]);
        assert_eq!(d.answer_in_terminal, Some("question_not_in_record"));
        let req = request_of(RequestId::from("rq_1"), "now", &d, None);
        assert_eq!(req.unavailable, Some(UnavailableReason::AnswerInTerminal));
        // Two in both: a card with both questions, answered from it.
        let (_d, f) = async_record(true);
        let mut d = collapsed(2);
        fill_collapsed(&mut d, Some(f.projection()), &[]);
        let req = request_of(RequestId::from("rq_2"), "now", &d, Some(f.projection()));
        assert_eq!(req.questions.iter().map(|q| q.text.as_str()).collect::<Vec<_>>(), ["Which color?", "Any title?"]);
        assert_eq!((req.unavailable, req.answer_by), (None, Some(AnswerBy::Questions)));
    }

    #[test]
    fn four_queued_questions_are_one_card_whose_id_and_question_ids_survive_answers() {
        let qs = r#"[{"title":"Colour — Which colour?","options":["Red","Blue"]},{"title":"Shape — Which shape?","options":["Circle","Square"]},{"title":"Name — What name?"},{"title":"Size — Which size?","options":["Small","Large"]}]"#;
        let (_d, f) = async_calls(&[("call_q", qs)], &[]);
        let mut d = collapsed(4);
        fill_collapsed(&mut d, Some(f.projection()), &[]);
        assert!(d.answerable(), "{d:?}");
        let req = request_of(request_id("tok", &d), "now", &d, Some(f.projection()));
        assert_eq!((req.unavailable.clone(), req.answer_by.clone(), req.types_text), (None, Some(AnswerBy::Questions), Some(true)));
        assert_eq!(req.options.iter().map(|o| (o.id.as_str(), o.kind.clone())).collect::<Vec<_>>(), [("submit", OptionKind::Submit)]);
        assert_eq!(req.questions.iter().map(|q| (q.text.as_str(), q.options.len(), q.allows_text)).collect::<Vec<_>>(),
            [("Colour — Which colour?", 2, Some(true)), ("Shape — Which shape?", 2, Some(true)), ("Name — What name?", 0, Some(true)), ("Size — Which size?", 2, Some(true))]);
        // Two answered (the panel counts two): the same request, the same ids for the two left.
        let (_d2, f2) = async_calls(&[("call_q", qs)], &[("call_q", 0, "Colour — Which colour?", "Red"), ("call_q", 1, "Shape — Which shape?", "Square")]);
        let mut left = collapsed(2);
        fill_collapsed(&mut left, Some(f2.projection()), &[]);
        let rest = request_of(request_id("tok", &left), "now", &left, Some(f2.projection()));
        assert_eq!(request_id("tok", &left), request_id("tok", &d));
        let ids = |r: &Request| r.questions.iter().map(|q| q.id.to_string()).collect::<Vec<_>>();
        assert_eq!(ids(&rest), ids(&req)[2..].to_vec());
        assert_eq!(rest.answer_by, Some(AnswerBy::Questions));
        // Three answered, one left: still that request, its last question's id.
        let (_d3, f3) = async_calls(
            &[("call_q", qs)],
            &[("call_q", 0, "Colour — Which colour?", "Red"), ("call_q", 1, "Shape — Which shape?", "Square"), ("call_q", 2, "Name — What name?", "violet")],
        );
        let mut one = collapsed(1);
        fill_collapsed(&mut one, Some(f3.projection()), &[]);
        let last = request_of(request_id("tok", &one), "now", &one, Some(f3.projection()));
        assert_eq!(request_id("tok", &one), request_id("tok", &d));
        assert_eq!((ids(&last), last.answer_by, last.unavailable), (ids(&req)[3..].to_vec(), Some(AnswerBy::Questions), None));
        assert_eq!(last.questions[0].options, req.questions[3].options);
    }

    /// Codex drops its queued questions when the turn that asked them ends
    /// (0.177.3): the queue card's request stays the same question form, as
    /// the record says (the panel's id, question ids, submit option and
    /// typed answers), until the next turn; its answer is one message with a
    /// block per answered question, a question without an answer left out.
    /// A lone question without options: answered in the terminal while the
    /// turn runs (`no_options`), answerable once it ended. The card says it
    /// lapsed (`turn_ended`) and offers `dismiss` beside `submit`; the
    /// panel's card, which Codex still holds, has neither. Before: read-only
    /// (`turn_ended`), no options; then no `lapsed` and no `dismiss`.
    #[test]
    fn queued_questions_whose_turn_ended_stay_one_card_answered_by_a_message() {
        use serde_json::json;
        let qs = r#"[{"title":"Colour — Which colour?","options":["Red","Blue"]},{"title":"Shape — Which shape?","options":["Circle","Square"]},{"title":"Name — What name?"},{"title":"Size — Which size?","options":["Small","Large"]}]"#;
        let (dir, f) = async_calls(&[("call_q", qs)], &[("call_q", 0, "Colour — Which colour?", "Red")]);
        let mut d = collapsed(3);
        fill_collapsed(&mut d, Some(f.projection()), &[]);
        let card = request_of(request_id("tok", &d), "now", &d, Some(f.projection()));
        // While the turn runs: the panel's card alone.
        assert_eq!(lapsed_queue("tok", f.projection(), &[]), None);
        let path = dir.path().join("rollout-2026-01-01T00-00-00-0199a0a0-0000-7000-8000-000000000004.jsonl");
        let more = |path: &std::path::Path, p: serde_json::Value| {
            let mut file = std::fs::OpenOptions::new().append(true).open(path).unwrap();
            std::io::Write::write_all(&mut file, format!("{}\n", json!({"timestamp": "2026-01-01T00:00:05.000Z", "type": "event_msg", "payload": p})).as_bytes()).unwrap();
            yahui_agents::read_all(path, yahui_agents::codex::factory).unwrap()
        };
        let f = more(&path, json!({"type": "task_complete", "turn_id": "t1", "last_agent_message": "Sent."}));
        let req = lapsed_queue("tok", f.projection(), &[]).expect("the card stays");
        assert_eq!((&req.id, &req.questions, &req.tool_call), (&card.id, &card.questions, &card.tool_call));
        let kinds = |r: &Request| r.options.iter().map(|o| (o.id.to_string(), o.label.clone(), o.kind.clone())).collect::<Vec<_>>();
        assert_eq!((card.lapsed.clone(), kinds(&card)), (None, vec![("submit".into(), "Submit".into(), OptionKind::Submit)]));
        assert_eq!(
            (req.lapsed.clone(), kinds(&req)),
            (Some(LapseReason::TurnEnded), vec![("submit".into(), "Submit".into(), OptionKind::Submit), ("dismiss".into(), "Dismiss".into(), OptionKind::Dismiss)])
        );
        assert_eq!((req.unavailable, req.answer_by.clone(), req.types_text, req.blocking), (None, Some(AnswerBy::Questions), Some(true), Some(false)));
        assert!(req.questions.iter().all(|q| q.allows_text == Some(true)), "{req:?}");
        // The answer: Shape's option and Name's text; Size left out.
        let q = &req.questions;
        let item = |i: usize, o: Option<usize>, t: Option<&str>| AnswerItem { question_id: q[i].id.clone(), option_ids: o.map(|o| q[i].options[o].id.clone()).into_iter().collect(), text: t.map(str::to_owned) };
        let answer = |option: &str, answers: Vec<AnswerItem>| RequestAnswer { request_id: req.id.clone(), option_id: OptionId::from(option), text: None, answers };
        let call = ItemId::from("t:call_q");
        let want = yahui_agents::codex::async_reply_message(&[(&call, &QuestionId::from("q1"), "Shape — Which shape?", "Square"), (&call, &QuestionId::from("q2"), "Name — What name?", "Ann")]);
        let got = lapsed_reply(f.projection(), &answer("submit", vec![item(1, None, Some("Ann")), item(0, Some(1), None), item(2, None, None)]), &[]);
        assert_eq!(got.ok(), want);
        // Refused before anything is typed.
        let refused = |a: RequestAnswer| lapsed_reply(f.projection(), &a, &[]).err().and_then(|e| e.details.and_then(|d| d.get(REFUSAL_REASON).and_then(|v| v.as_str().map(str::to_owned))));
        let mut unknown = item(0, None, Some("x"));
        unknown.question_id = QuestionId::from("t:call_q/q0");
        for (why, a) in [
            ("nothing answered", answer("submit", vec![item(0, None, None)])),
            ("another option", answer("o1", vec![item(0, Some(0), None)])),
            ("a question answered before", answer("submit", vec![unknown])),
            ("twice", answer("submit", vec![item(0, Some(0), None), item(0, Some(1), None)])),
            ("option and text", answer("submit", vec![item(0, Some(0), Some("x"))])),
            ("dismiss, which is no message", answer("dismiss", vec![])),
        ] {
            assert_eq!(refused(a).as_deref(), Some("option_gone"), "{why}");
        }
        // The next turn begins: gone.
        let f = more(&path, json!({"type": "task_started", "turn_id": "t2"}));
        assert_eq!(lapsed_queue("tok", f.projection(), &[]), None);
        // Every question answered before the turn ended: nothing lapsed.
        let all = [("call_q", 0, "Colour — Which colour?", "Red"), ("call_q", 1, "Shape — Which shape?", "Circle"), ("call_q", 2, "Name — What name?", "Ann"), ("call_q", 3, "Size — Which size?", "Small")];
        let (dir2, _) = async_calls(&[("call_q", qs)], &all);
        let p2 = dir2.path().join("rollout-2026-01-01T00-00-00-0199a0a0-0000-7000-8000-000000000004.jsonl");
        assert_eq!(lapsed_queue("tok", more(&p2, json!({"type": "task_complete", "turn_id": "t1"})).projection(), &[]), None);
        // A lone question without options: in the terminal while the turn
        // runs, answerable by its text once it ended.
        let (dir3, f3) = async_calls(&[("call_1", r#"[{"title":"Any title?"}]"#)], &[]);
        let mut lone = collapsed(1);
        fill_collapsed(&mut lone, Some(f3.projection()), &[]);
        let running = request_of(request_id("tok", &lone), "now", &lone, Some(f3.projection()));
        assert_eq!((running.unavailable, running.unavailable_detail.as_deref()), (Some(UnavailableReason::AnswerInTerminal), Some("no_options")));
        let p3 = dir3.path().join("rollout-2026-01-01T00-00-00-0199a0a0-0000-7000-8000-000000000004.jsonl");
        let f3 = more(&p3, json!({"type": "task_complete", "turn_id": "t1"}));
        let ended = lapsed_queue("tok", f3.projection(), &[]).expect("the card stays");
        assert_eq!((&ended.id, ended.unavailable, ended.types_text, ended.questions[0].allows_text), (&running.id, None, Some(true), Some(true)));
        let typed = RequestAnswer { request_id: ended.id.clone(), option_id: OptionId::from("submit"), text: None, answers: vec![AnswerItem { question_id: ended.questions[0].id.clone(), option_ids: vec![], text: Some("Plain".into()) }] };
        let call1 = ItemId::from("t:call_1");
        assert_eq!(lapsed_reply(f3.projection(), &typed, &[]).ok(), yahui_agents::codex::async_reply_message(&[(&call1, &QuestionId::from("q0"), "Any title?", "Plain")]));
    }

    /// Lapsed questions the user dismissed stay away while their turn is the
    /// current one, whether the record is read again or not; the mark is
    /// kept while a record read only up to an earlier point has not reached
    /// the turn, and is forgotten once a later turn began, whose own
    /// lapsed questions are offered. Before: there was no dismissal.
    #[test]
    fn dismissed_lapsed_questions_stay_away_until_a_later_turn() {
        use serde_json::json;
        let (dir, f) = async_calls(&[("call_q", r#"[{"title":"Colour — Which colour?","options":["Red","Blue"]}]"#)], &[]);
        let path = dir.path().join("rollout-2026-01-01T00-00-00-0199a0a0-0000-7000-8000-000000000004.jsonl");
        let more = |lines: &[serde_json::Value]| {
            let mut file = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
            for p in lines {
                std::io::Write::write_all(&mut file, format!("{}\n", json!({"timestamp": "2026-01-01T00:00:05.000Z", "type": p["t"], "payload": p["p"]})).as_bytes()).unwrap();
            }
            yahui_agents::read_all(&path, yahui_agents::codex::factory).unwrap()
        };
        let t1 = f.projection().current_turn_id().cloned().expect("the asking turn");
        // The panel's card while the turn runs: the id the lapsed card keeps.
        let mut live = collapsed(1);
        fill_collapsed(&mut live, Some(f.projection()), &[]);
        let live = request_id("tok", &live);
        // Pages seen in this turn say nothing of a later one.
        let mut seen = QueueSeen::default();
        seen.saw(&collapsed(1), f.projection());
        // Running: no lapsed card; nothing to forget (the mark's turn is current).
        assert_eq!(lapsed_offered("tok", f.projection(), Some(&t1), &[]), None);
        assert!(!dismissal_stale(&t1, f.projection()));
        let ended = more(&[json!({"t": "event_msg", "p": {"type": "task_complete", "turn_id": "t1"}})]);
        let card = lapsed_offered("tok", ended.projection(), None, &[]).expect("offered");
        assert_eq!(card.id, live, "the lapsed card keeps the panel's id");
        assert_eq!(lapsed_offered("tok", ended.projection(), Some(&t1), &[]), None, "dismissed");
        assert!(!dismissal_stale(&t1, ended.projection()));
        // A record read only as far as an earlier turn keeps the mark.
        let head: Vec<String> = std::fs::read_to_string(&path).unwrap().lines().take(1).map(str::to_owned).collect();
        let early = dir.path().join("rollout-2026-01-01T00-00-00-0199a0a0-0000-7000-8000-000000000005.jsonl");
        std::fs::write(&early, format!("{}\n{}\n", head[0], json!({"timestamp": "2026-01-01T00:00:00.000Z", "type": "event_msg", "payload": {"type": "task_started", "turn_id": "t0"}}))).unwrap();
        let before = yahui_agents::read_all(&early, yahui_agents::codex::factory).unwrap();
        assert!(before.projection().current_turn_id().is_some_and(|t| *t != t1));
        assert!(!dismissal_stale(&t1, before.projection()));
        // The next turn begins: the mark goes; that turn ends with questions of its own: offered.
        let next = more(&[json!({"t": "event_msg", "p": {"type": "task_started", "turn_id": "t2"}})]);
        assert!(dismissal_stale(&t1, next.projection()));
        let asks = json!({"questions": [{"title": "Shape — Which shape?", "options": ["Circle", "Square"]}]}).to_string();
        let later = more(&[
            json!({"t": "response_item", "p": {"type": "function_call", "name": "request_user_input_async", "arguments": asks, "call_id": "call_r"}}),
            json!({"t": "response_item", "p": {"type": "function_call_output", "call_id": "call_r", "output": "{\"accepted\":true}"}}),
            json!({"t": "event_msg", "p": {"type": "task_complete", "turn_id": "t2"}}),
        ]);
        let again = lapsed_offered("tok", later.projection(), None, &[]).expect("the later turn's questions");
        assert_ne!(again.id, card.id, "two turns, two requests");
        assert!(seen.gone(later.projection()).is_empty());
        assert_eq!((again.lapsed, again.questions.iter().map(|q| q.text.as_str()).collect::<Vec<_>>()), (Some(LapseReason::TurnEnded), vec!["Shape — Which shape?"]));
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
        recheck(&mut state, Some(early.projection()), &[]);
        recheck(&mut state, None, &[]);
        assert_eq!(state.dialog().unwrap().answer_in_terminal, Some("question_not_in_record"));
        recheck(&mut state, Some(f.projection()), &[]);
        let d = state.dialog().unwrap();
        assert_eq!(d.answer_in_terminal, None);
        let req = request_of(RequestId::from("rq_1"), "now", d, Some(f.projection()));
        assert_eq!((req.unavailable, req.answer_by), (None, Some(AnswerBy::Questions)));
        // Another reason the form is answered in the terminal stays.
        let mut d = long_form_screen();
        d.answer_in_terminal = Some("selection_unreadable");
        let mut state = ScreenState::Dialog { dialog: d };
        recheck(&mut state, Some(f.projection()), &[]);
        assert_eq!(state.dialog().unwrap().answer_in_terminal, Some("selection_unreadable"));
    }

    /// A Codex 0.177.3 record in Default mode (shapes as observed in a test
    /// session, text invented), its first `upto` lines: the prompt, the
    /// asynchronous question's direct call, the `AgentMessage` Codex
    /// writes with it (`delivery: "async"`, the questions again, hidden),
    /// the call's output; the turn still running.
    fn async_record_177(upto: usize) -> (tempfile::TempDir, yahui_agents::Follower) {
        use serde_json::json;
        let id = "0199c0c0-0000-7000-8000-0000000000e1";
        let turn = "0199c0c0-0000-7000-8000-0000000000e2";
        let r = |s: u32, t: &str, p: serde_json::Value| json!({"timestamp": format!("2026-01-03T05:00:{s:02}.000Z"), "type": t, "payload": p}).to_string();
        let m = json!({"turn_id": turn, "create_time": 1_767_416_400.0});
        let qs = json!([{"title": "Which color for the fence?", "options": ["Red", "Green", "Blue"]}]);
        let lines = [
            r(0, "session_meta", json!({"session_id": id, "id": id, "timestamp": "2026-01-03T05:00:00.000Z", "cwd": "/Users/example/fence", "originator": "codex-tui", "cli_version": "0.177.3", "source": "cli", "model_provider": "provider"})),
            r(0, "event_msg", json!({"type": "task_started", "turn_id": turn, "root_turn_id": turn, "started_at": 1_767_416_400, "collaboration_mode_kind": "default"})),
            r(0, "response_item", json!({"type": "message", "id": "msg_1", "role": "user", "content": [{"type": "input_text", "text": "Ask me which color the fence should be."}], "internal_chat_message_metadata_passthrough": m})),
            r(0, "event_msg", json!({"type": "item_completed", "thread_id": id, "turn_id": turn, "item": {"type": "UserMessage", "id": "u1", "client_id": "c1", "content": [{"type": "text", "text": "Ask me which color the fence should be.", "text_elements": []}]}})),
            r(35, "response_item", json!({"type": "function_call", "status": "completed", "id": "fc_1", "name": "request_user_input_async", "arguments": json!({"questions": qs}).to_string(), "call_id": "call_fence", "internal_chat_message_metadata_passthrough": m})),
            r(35, "event_msg", json!({"type": "item_completed", "thread_id": id, "turn_id": turn, "item": {"type": "AgentMessage", "id": "am_1", "content": [{"type": "Text", "text": "Which color for the fence? Red, Green or Blue."}], "phase": "final_answer", "delivery": "async", "questions": qs}})),
            r(35, "response_item", json!({"type": "function_call_output", "id": "fco_1", "call_id": "call_fence", "output": "{\"accepted\":true}", "internal_chat_message_metadata_passthrough": m})),
        ];
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(format!("rollout-2026-01-03T05-00-00-{id}.jsonl"));
        std::fs::write(&path, lines[..upto.min(lines.len())].join("\n") + "\n").unwrap();
        let f = yahui_agents::read_all(&path, yahui_agents::codex::factory).unwrap();
        (dir, f)
    }

    /// Codex 0.177.3's queued question (Default mode, the model's direct
    /// call): the terminal's status changes the moment the panel is drawn,
    /// so the screen can be read before the record's call line is. Read
    /// then, it is `question_not_in_record`; once the record is read the
    /// card has the question and its options, answerable, without another
    /// screen read (a new watch's snapshot is built before any other read
    /// of the screen).
    #[test]
    fn a_collapsed_question_read_before_its_call_is_filled_with_the_record() {
        let (_before, early) = async_record_177(4);
        let (_after, f) = async_record_177(usize::MAX);
        let screen = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../yahui-agents/tests/fixtures/screens/codex/v177-async-collapsed.txt");
        let mut d = match scr::codex::read(&scr::Screen::from_text(&std::fs::read_to_string(screen).unwrap())) {
            ScreenState::Dialog { dialog } => dialog,
            other => panic!("{other:?}"),
        };
        assert!(is_collapsed(&d));
        fill_collapsed(&mut d, Some(early.projection()), &[]);
        assert_eq!(d.answer_in_terminal, Some("question_not_in_record"));
        let unread = d.fingerprint();
        let mut state = ScreenState::Dialog { dialog: d };
        // The record still without the call: still in the terminal.
        recheck(&mut state, Some(early.projection()), &[]);
        recheck(&mut state, None, &[]);
        assert_eq!(state.dialog().unwrap().answer_in_terminal, Some("question_not_in_record"));
        recheck(&mut state, Some(f.projection()), &[]);
        let d = state.dialog().unwrap();
        assert_eq!((d.answer_in_terminal, d.question.as_deref()), (None, Some("Which color for the fence?")));
        assert_eq!(d.options.iter().map(|o| o.label.as_str()).collect::<Vec<_>>(), ["Red", "Green", "Blue", "Other"]);
        // Another request than the one without text.
        assert_ne!(d.fingerprint(), unread);
        let req = request_of(RequestId::from("rq_1"), "now", d, Some(f.projection()));
        assert_eq!((req.kind, req.unavailable, req.unavailable_detail.as_deref()), (RequestKind::Question, None, None));
        assert_eq!(req.questions.iter().map(|q| q.text.as_str()).collect::<Vec<_>>(), ["Which color for the fence?"]);
        assert_eq!(req.options.iter().map(|o| (o.id.as_str(), o.kind.clone())).collect::<Vec<_>>(), [("submit", OptionKind::Submit)]);
        assert_eq!((req.answer_by, req.questions[0].options.len()), (Some(AnswerBy::Questions), 3));
        assert_eq!((req.types_text, req.blocking), (Some(true), Some(false)));
        assert_eq!(req.tool_call.as_ref().map(|i| i.as_str()), Some("t:call_fence"));
        // Filled once, it stays as it is.
        let before = state.clone();
        recheck(&mut state, Some(f.projection()), &[]);
        assert_eq!(state, before);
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
        let req = record_question("b_1", f.projection(), None).expect("a question");
        assert_eq!((req.kind.clone(), req.unavailable, req.unavailable_detail.as_deref()), (RequestKind::Question, Some(UnavailableReason::AnswerInTerminal), Some("unknown_dialog")));
        assert_eq!((req.answer_by.clone(), req.types_text, req.blocking, req.title.clone(), req.message.clone()), (None, None, Some(true), None, None));
        assert_eq!(req.questions.len(), 1);
        assert_eq!(req.options.iter().map(|o| (o.id.as_str(), o.label.as_str(), o.kind.clone())).collect::<Vec<_>>(), [("q0o0", "Red", OptionKind::Submit), ("q0o1", "Green", OptionKind::Submit)]);
        let call = f.projection().item(req.tool_call.as_ref().expect("its call")).unwrap();
        assert!(matches!(&call.body, ItemBody::ToolCall(t) if t.call_id == "toolu_0"), "{call:?}");
        assert_eq!(req.created_at, call.created_at);
        assert_eq!(record_question("b_1", f.projection(), None).unwrap().id, req.id, "the same while the call is open");
        assert_ne!(record_question("b_2", f.projection(), None).unwrap().id, req.id, "another binding, another id");

        let two = serde_json::json!([question("Which colour?", &["Red", "Green"]), question("Which size?", &["Small", "Large"])]);
        let (_d, f) = claude_asks(std::slice::from_ref(&two), &[]);
        let req = record_question("b_1", f.projection(), None).expect("a question");
        assert_eq!(req.questions.iter().map(|q| q.text.as_str()).collect::<Vec<_>>(), ["Which colour?", "Which size?"]);
        assert!(req.options.is_empty());

        // Answered: nothing open. Two open calls: none. One of two answered:
        // the other.
        let (_d, f) = claude_asks(std::slice::from_ref(&one), &[0]);
        assert_eq!(record_question("b_1", f.projection(), None), None);
        let (_d, f) = claude_asks(&[one.clone(), two.clone()], &[]);
        assert_eq!(record_question("b_1", f.projection(), None), None);
        let (_d, f) = claude_asks(&[one.clone(), two.clone()], &[0]);
        assert_eq!(record_question("b_1", f.projection(), None).map(|q| q.questions.len()), Some(2));
        // A question without options (a typed answer only): none.
        let bare = serde_json::json!([question("Which colour?", &["Red"]), {"question": "Anything else?", "header": "More", "options": []}]);
        let (_d, f) = claude_asks(&[bare], &[]);
        assert_eq!(record_question("b_1", f.projection(), None), None);
        // No call in the record: none.
        let (_d, f) = long_form_record(1);
        assert_eq!(record_question("b_1", f.projection(), None), None);
    }

    /// A screen Claude Code's reader does not know (another header and hint
    /// row than any release observed) with the options of the record's
    /// question "Which colour?" (Red, Green) as numbered rows, the agent's
    /// typed-answer row after them; `rows` replaces them.
    fn unknown_picker(rows: &str) -> scr::Screen {
        let rule = "─".repeat(60);
        scr::Screen::from_text(&format!("{rule}\n  Question · H\n\n  Which colour?\n{rows}\n\n  Press a number to choose, Esc to cancel\n"))
    }

    /// Where the agent's pickers take a row's number and the screen shows
    /// the record's one question as numbered rows, the question only the
    /// record shows is answered from Yahui (no `unavailable`), with the same
    /// id and options; else in the terminal as before: rows that differ,
    /// several questions, several choices.
    #[test]
    fn a_question_only_the_record_shows_is_answered_by_number_when_its_rows_match() {
        let picker = unknown_picker("  ❯ 1. Red\n       d\n    2. Green\n       d\n    3. Type something else");
        assert!(matches!(scr::claude::read(&picker), ScreenState::Unknown { .. }));
        assert!(pickable(&scr::claude::read(&picker)));
        assert!(!pickable(&EMPTY), "the input box: no picker");
        let one = serde_json::json!([question("Which colour?", &["Red", "Green"])]);
        let (_d, f) = claude_asks(std::slice::from_ref(&one), &[]);
        let terminal = record_question("b_1", f.projection(), None).unwrap();
        let req = record_question("b_1", f.projection(), Some(&picker)).expect("a question");
        assert_eq!((req.unavailable, req.unavailable_detail.as_deref()), (None, None));
        assert_eq!((req.id.clone(), req.options.clone(), req.questions.clone()), (terminal.id, terminal.options, terminal.questions));
        // Rows that are not the options: in the terminal.
        let other = unknown_picker("  ❯ 1. Green\n    2. Red");
        assert_eq!(record_question("b_1", f.projection(), Some(&other)).unwrap().unavailable_detail.as_deref(), Some("unknown_dialog"));
        assert_eq!(picked(&record_question("b_1", f.projection(), None).unwrap().questions, &other), Err("label_differs"));
        // Several questions, several choices: in the terminal.
        let two = serde_json::json!([question("Which colour?", &["Red", "Green"]), question("Which size?", &["Red", "Green"])]);
        let (_d, f) = claude_asks(&[two], &[]);
        assert_eq!(record_question("b_1", f.projection(), Some(&picker)).unwrap().unavailable, Some(UnavailableReason::AnswerInTerminal));
        let mut multi = question("Which colour?", &["Red", "Green"]);
        multi["multiSelect"] = serde_json::json!(true);
        let (_d, f) = claude_asks(&[serde_json::json!([multi])], &[]);
        let req = record_question("b_1", f.projection(), Some(&picker)).unwrap();
        assert_eq!((req.unavailable, picked(&req.questions, &picker)), (Some(UnavailableReason::AnswerInTerminal), Err("multi_select")));
    }

    /// What the record shows answered to an open call: nothing while it
    /// runs, the label chosen once its result is written (Claude Code's
    /// `toolUseResult.answers`, keyed by the question's text), nothing
    /// chosen for a call that ended without an answer.
    #[test]
    fn an_answer_by_number_is_confirmed_by_the_label_the_record_shows() {
        use serde_json::json;
        let one = json!([question("Which colour?", &["Red", "Green"])]);
        let (_d, f) = claude_asks(std::slice::from_ref(&one), &[]);
        let item = record_question("b_1", f.projection(), None).unwrap().tool_call.unwrap();
        assert_eq!(recorded_choice(f.projection(), &item), None, "open: no answer yet");
        let (_d, f) = claude_asks(std::slice::from_ref(&one), &[0]);
        let item = scr::pages::open_calls(f.projection()).first().map(|c| c.item.clone());
        assert_eq!(item, None, "answered: not open");
        // The answer as Claude Code writes it.
        let ts = "2026-01-01T00:00:00.000Z";
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("0199a0a0-0000-7000-8000-0000000000a6.jsonl");
        let lines = [
            json!({"type": "user", "uuid": "u1", "sessionId": "s1", "timestamp": ts, "cwd": "/w", "message": {"role": "user", "content": "Ask me"}}),
            json!({"type": "assistant", "uuid": "a1", "parentUuid": "u1", "sessionId": "s1", "timestamp": ts, "requestId": "req-1",
                   "message": {"id": "msg-1", "model": "model-x", "role": "assistant", "stop_reason": "tool_use",
                               "content": [{"type": "tool_use", "id": "toolu_0", "name": "AskUserQuestion", "input": {"questions": one}}]}}),
            json!({"type": "user", "uuid": "r0", "parentUuid": "a1", "sessionId": "s1", "timestamp": ts,
                   "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "toolu_0", "content": "User has answered your questions: \"Which colour?\"=\"Green\"."}]},
                   "toolUseResult": {"questions": one, "answers": {"Which colour?": "Green"}}}),
        ];
        std::fs::write(&path, lines.iter().map(|l| l.to_string()).collect::<Vec<_>>().join("\n") + "\n").unwrap();
        let f = yahui_agents::read_all(&path, yahui_agents::claude::factory).unwrap();
        let item = f.projection().page(None, 10).0.iter().find(|it| matches!(&it.body, ItemBody::ToolCall(t) if t.call_id == "toolu_0")).map(|it| it.id.clone()).unwrap();
        assert_eq!(recorded_choice(f.projection(), &item), Some(vec!["Green".to_owned()]));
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
    /// question with its options, Submit, typed answers from the card (the
    /// question's secrecy not known), about the open call, its identity the
    /// call's with the screen's. Before: `question_not_in_record`; then
    /// typed answers in the terminal (no `types_text`).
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
        // "None of the above" takes notes: typed from the card where the
        // terminal's runtime pastes (the source checks it when it reads the
        // screen); a secret question is drawn as any other.
        assert_eq!((req.types_text, q.secret, q.secret_unknown), (Some(true), None, Some(true)));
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
    /// (the call's), seen from then, with the deadline of the countdown it
    /// shows. Before: the old id stayed until the next screen read, and an
    /// answer to it was `request_changed`; then the new id came without
    /// the deadline.
    #[test]
    fn a_screen_question_checked_again_is_the_request_of_its_call() {
        let (_e, early) = codex_exec_record(&[]);
        let (_f, f) = codex_exec_record(&[("call_ask", false)]);
        let token = BindingToken::from("b_1");
        let mut d = form_screen("codex", "v177-ask-whole");
        scr::ask::check(&mut d, Some(early.projection()));
        assert_eq!(d.answer_in_terminal, Some("question_not_in_record"));
        let first = request_id(token.as_str(), &d);
        let due = SystemTime::now() + Duration::from_secs(30);
        let mut o = ScreenObs { state: ScreenState::Dialog { dialog: d }, status: Some("blocked".into()), at: Instant::now(), record_rev: 1, follow_ups: 0, request: Some((first.clone(), "then".into())), deadline: Some(due), answered: None };
        recheck(&mut o.state, Some(f.projection()), &[]);
        renew_request(&mut o, Some(&token));
        assert_eq!(o.deadline, Some(due));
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
        assert!(!due(Some(&obs(EMPTY, "done", DIALOG_EVERY)), Some("done"), 1, false, false));
        assert!(due(Some(&obs(EMPTY, "done", INPUT_EVERY)), Some("done"), 1, false, false));
        assert!(due(Some(&obs(EMPTY, "idle", INPUT_EVERY)), Some("idle"), 1, false, false));
        // No status: the box shown decides sending, so it is read again too.
        assert!(due(Some(&obs(EMPTY, "unknown", INPUT_EVERY)), Some("unknown"), 1, false, false));
        // Working: typed text goes into the agent's queue; not read for it.
        assert!(!due(Some(&obs(EMPTY, "working", INPUT_EVERY * 3)), Some("working"), 1, false, false));
    }

    /// A session check that tells held sessions apart stands only while the
    /// reads come without a gap: the terminal is read every INPUT_EVERY
    /// whatever its status, a turn included.
    #[test]
    fn a_standing_session_check_is_read_whatever_the_status() {
        for (state, status) in [(EMPTY, "working"), (EMPTY, "done"), (DRAFT, "working")] {
            assert!(due(Some(&obs(state.clone(), status, INPUT_EVERY)), Some(status), 1, false, true), "{status}");
            assert!(!due(Some(&obs(state, status, Duration::from_millis(100))), Some(status), 1, false, true), "{status}");
        }
    }

    #[test]
    fn a_held_message_is_read_again_while_the_agent_works() {
        assert!(due(Some(&obs(EMPTY, "working", DIALOG_EVERY)), Some("working"), 1, true, false));
        assert!(!due(Some(&obs(EMPTY, "working", Duration::from_millis(100))), Some("working"), 1, true, false));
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
            | U::NothingHeld
            | U::Unreachable => r.word(),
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
            U::Unreachable,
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

    /// Codex's hook prompt as a request: "Review hooks" is offered as
    /// chosen in the terminal (`in_terminal`), the other two are answered
    /// here. Before: "Review hooks" of kind `open`, answered by Enter.
    #[test]
    fn the_hook_prompt_offers_review_in_the_terminal() {
        let req = request_of(RequestId::from("rq_1"), "now", &codex_dialog(&codex_hooks::prompt(0)), None);
        assert_eq!((req.kind.clone(), req.title.as_deref()), (RequestKind::Trust, Some("Hooks need review")));
        let got: Vec<(&str, &str, Option<bool>)> = req.options.iter().map(|o| (o.id.as_str(), o.kind.as_str(), o.in_terminal)).collect();
        assert_eq!(got, [("o1", "other", Some(true)), ("o2", "allow_always", None), ("o3", "skip", None)]);
    }
}

/// Codex 0.177's hook prompt as the source's tests draw it, in the shape
/// of the readers' `v177-hooks-prompt*` fixtures, as text (the fake
/// backend moves a text screen's cursor), and the readers' fixtures.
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
}
