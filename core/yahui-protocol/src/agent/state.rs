//! Client-side state of one conversation, and the outbox of what Yahui sent.
//!
//! [`ConversationState`] is a pure reducer: snapshot → state, patch → state,
//! history page → state. A patch is applied to a candidate and published only
//! if every step succeeds; any error keeps the last good state and means the
//! client must watch again (like the catalog). It keeps no state of its own
//! beyond what the source sent.
//!
//! [`Outbox`] is the only Yahui-owned state: intents this client sent whose
//! effect the agent's state does not show yet.

use super::content::{Block, Body, INLINE_MAX_BYTES};
use super::intent::{AgentIntent, AnswerOutcome, AnswerResult, Receipt};
use super::item::{Item, ItemBody, UserMessage};
use super::live::{ActivityState, Delivery, LiveState, QueueEntry};
use super::session::{Capabilities, Conversation, SessionInfo};
use super::transport::{
    AgentHistoryResult, AgentItemsResult, AgentPatch, AgentReset, ConversationSnapshot, PageInfo,
};
use super::turn::{Turn, TurnState};
use super::{ItemId, TurnId};
use crate::command::{Command, CommandState};
use crate::ids::{CommandId, ConversationId, Position, Revision};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Why an update was not applied. The previous state is always kept; every
/// error means "watch again".
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AgentStateError {
    #[error("update is for conversation {got}, state is {expected}")]
    ConversationMismatch {
        expected: ConversationId,
        got: ConversationId,
    },
    #[error("generation {got} does not match {current}")]
    GenerationMismatch { current: String, got: String },
    #[error("patch base revision {got} does not match current revision {current}")]
    BaseRevisionMismatch { current: Revision, got: Revision },
    #[error("duplicate {entity} id {id}")]
    DuplicateId { entity: &'static str, id: String },
    #[error("append to item {item}: base revision {got}, item is at {current}")]
    AppendBase {
        item: ItemId,
        current: Revision,
        got: Revision,
    },
    #[error("append to item {item}: block {block} is not an inline text block")]
    AppendTarget { item: ItemId, block: u32 },
    #[error("append to item {item} would exceed the inline limit")]
    AppendTooLarge { item: ItemId },
    #[error("conversation was reset to generation {generation}: {reason}")]
    Reset { generation: String, reason: String },
}

/// The state of one conversation as the client shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct ConversationState {
    conversation: Conversation,
    revision: Revision,
    info: SessionInfo,
    live: Option<LiveState>,
    capabilities: Capabilities,
    turns: BTreeMap<TurnId, Turn>,
    items: BTreeMap<ItemId, Item>,
    page: PageInfo,
}

/// Timeline order: position, then id.
fn timeline(a: &Item, b: &Item) -> Ordering {
    a.position.numeric_cmp(&b.position).then_with(|| a.id.cmp(&b.id))
}

fn newer_or_same(incoming: &Revision, existing: &Revision) -> bool {
    incoming.numeric_cmp(existing) != Ordering::Less
}

/// Whether `incoming` takes the place of `existing` (the same item): a
/// newer revision does; at the same revision anything does but a head over
/// the whole item (a head of a revision never hides details already read).
fn replaces(incoming: &Item, existing: &Item) -> bool {
    match incoming.revision.numeric_cmp(&existing.revision) {
        Ordering::Greater => true,
        Ordering::Equal => !(incoming.head && !existing.head),
        Ordering::Less => false,
    }
}

impl ConversationState {
    pub fn from_snapshot(s: ConversationSnapshot) -> Result<Self, AgentStateError> {
        let mut items = BTreeMap::new();
        for it in s.items {
            if items.contains_key(&it.id) {
                return Err(AgentStateError::DuplicateId {
                    entity: "item",
                    id: it.id.to_string(),
                });
            }
            items.insert(it.id.clone(), it);
        }
        let mut turns = BTreeMap::new();
        for t in s.turns {
            if turns.contains_key(&t.id) {
                return Err(AgentStateError::DuplicateId {
                    entity: "turn",
                    id: t.id.to_string(),
                });
            }
            turns.insert(t.id.clone(), t);
        }
        Ok(ConversationState {
            conversation: s.conversation,
            revision: s.revision,
            info: s.info,
            live: s.live,
            capabilities: s.capabilities,
            turns,
            items,
            page: s.page,
        })
    }

    /// Applies a patch atomically.
    pub fn apply_patch(&mut self, p: &AgentPatch) -> Result<(), AgentStateError> {
        if p.conversation_id != self.conversation.id {
            return Err(AgentStateError::ConversationMismatch {
                expected: self.conversation.id.clone(),
                got: p.conversation_id.clone(),
            });
        }
        if p.generation != self.conversation.generation {
            return Err(AgentStateError::GenerationMismatch {
                current: self.conversation.generation.clone(),
                got: p.generation.clone(),
            });
        }
        if p.base_revision != self.revision {
            return Err(AgentStateError::BaseRevisionMismatch {
                current: self.revision.clone(),
                got: p.base_revision.clone(),
            });
        }
        let mut seen = BTreeSet::new();
        for it in &p.items {
            if !seen.insert(it.id.as_str()) {
                return Err(AgentStateError::DuplicateId {
                    entity: "item",
                    id: it.id.to_string(),
                });
            }
        }
        // The items this patch touches, staged (`None`: removed) so that a
        // failing append leaves the state as it was; only these are copied.
        let mut staged: HashMap<&ItemId, Option<Item>> = HashMap::new();
        for id in &p.removed_items {
            staged.insert(id, None);
        }
        for it in &p.items {
            let current = match staged.get(&it.id) {
                Some(v) => v.as_ref(),
                None => self.items.get(&it.id),
            };
            if current.is_none_or(|old| replaces(it, old)) {
                staged.insert(&it.id, Some(it.clone()));
            }
        }
        for a in &p.appends {
            let target = || AgentStateError::AppendTarget {
                item: a.item_id.clone(),
                block: a.block,
            };
            let slot = match staged.entry(&a.item_id) {
                std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                std::collections::hash_map::Entry::Vacant(e) => e.insert(self.items.get(&a.item_id).cloned()),
            };
            let item = slot.as_mut().ok_or_else(target)?;
            if item.revision != a.base_revision {
                return Err(AgentStateError::AppendBase {
                    item: a.item_id.clone(),
                    current: item.revision.clone(),
                    got: a.base_revision.clone(),
                });
            }
            let blocks = item.body.blocks_mut().ok_or_else(target)?;
            match blocks.get_mut(a.block as usize) {
                Some(Block::Text {
                    body:
                        Body {
                            text: Some(text),
                            content: None,
                            ..
                        },
                }) => {
                    if (text.len() + a.text.len()) as u64 > INLINE_MAX_BYTES {
                        return Err(AgentStateError::AppendTooLarge {
                            item: a.item_id.clone(),
                        });
                    }
                    text.push_str(&a.text);
                }
                _ => return Err(target()),
            }
            item.revision = a.revision.clone();
        }
        // Nothing below fails: commit.
        for (id, it) in staged {
            match it {
                Some(it) => {
                    self.items.insert(id.clone(), it);
                }
                None => {
                    self.items.remove(id);
                }
            }
        }
        for id in &p.removed_turns {
            self.turns.remove(id);
        }
        if let Some(c) = &p.conversation {
            self.conversation = c.clone();
        }
        for t in &p.turns {
            self.upsert_turn(t.clone());
        }
        if let Some(i) = &p.info {
            self.info = i.clone();
        }
        if let Some(c) = &p.capabilities {
            self.capabilities = c.clone();
        }
        if let Some(l) = &p.live {
            self.live = l.clone();
        }
        self.revision = p.revision.clone();
        Ok(())
    }

    /// A reset always ends this state: the caller watches again.
    pub fn apply_reset(&self, r: &AgentReset) -> AgentStateError {
        AgentStateError::Reset {
            generation: r.generation.clone(),
            reason: r.reason.clone(),
        }
    }

    /// Merges an earlier page. Items already known at an equal or newer
    /// revision are kept (live updates win over the page).
    pub fn merge_history(&mut self, page: AgentHistoryResult) -> Result<(), AgentStateError> {
        if page.generation != self.conversation.generation {
            return Err(AgentStateError::GenerationMismatch {
                current: self.conversation.generation.clone(),
                got: page.generation,
            });
        }
        for it in page.items {
            self.upsert_item(it);
        }
        for t in page.turns {
            self.upsert_turn(t);
        }
        self.page = page.page;
        Ok(())
    }

    /// Merges an `agent.items` result: items by revision (as a history
    /// page; a head never hides the whole item of the same revision). The
    /// page cursor is the timeline's and stays.
    pub fn merge_items(&mut self, r: AgentItemsResult) -> Result<(), AgentStateError> {
        if r.generation != self.conversation.generation {
            return Err(AgentStateError::GenerationMismatch {
                current: self.conversation.generation.clone(),
                got: r.generation,
            });
        }
        for it in r.items {
            self.upsert_item(it);
        }
        Ok(())
    }

    fn upsert_item(&mut self, it: Item) {
        match self.items.get(&it.id) {
            Some(old) if !replaces(&it, old) => {}
            _ => {
                self.items.insert(it.id.clone(), it);
            }
        }
    }

    fn upsert_turn(&mut self, t: Turn) {
        match self.turns.get(&t.id) {
            Some(old) if !newer_or_same(&t.revision, &old.revision) => {}
            _ => {
                self.turns.insert(t.id.clone(), t);
            }
        }
    }

    pub fn conversation(&self) -> &Conversation {
        &self.conversation
    }
    pub fn revision(&self) -> &Revision {
        &self.revision
    }
    pub fn info(&self) -> &SessionInfo {
        &self.info
    }
    /// `None`: no agent process is bound.
    pub fn live(&self) -> Option<&LiveState> {
        self.live.as_ref()
    }
    pub fn capabilities(&self) -> &Capabilities {
        &self.capabilities
    }

    /// The conversation as a client holds it while no hub reaches its
    /// machine (03.03 §8 "Unreachable"): items, turns and info as last
    /// received; every intent off with `unreachable`
    /// ([`Capabilities::unreachable`]); the live state as last received,
    /// with its activity's freshness `stale`. Only the next snapshot puts
    /// the source's state back.
    pub fn hold_unreachable(&mut self) {
        self.capabilities = self.capabilities.unreachable();
        if let Some(l) = self.live.as_mut() {
            l.activity.freshness = crate::catalog::Freshness::Stale;
        }
    }

    /// Whether the client holds it as unreachable ([`Self::hold_unreachable`]).
    pub fn held_unreachable(&self) -> bool {
        self.capabilities.unavailable.values().any(|r| *r == super::session::UnavailableReason::Unreachable)
    }
    pub fn page(&self) -> &PageInfo {
        &self.page
    }
    pub fn item(&self, id: &str) -> Option<&Item> {
        self.items.get(id)
    }
    pub fn turn(&self, id: &str) -> Option<&Turn> {
        self.turns.get(id)
    }

    /// Every item, unordered (no sort: for readers that order themselves).
    pub fn item_values(&self) -> impl Iterator<Item = &Item> {
        self.items.values()
    }

    pub fn item_count(&self) -> usize {
        self.items.len()
    }

    /// Items in timeline order (position, then id).
    pub fn items(&self) -> Vec<&Item> {
        let mut v: Vec<&Item> = self.items.values().collect();
        v.sort_by(|a, b| {
            a.position
                .numeric_cmp(&b.position)
                .then_with(|| a.id.cmp(&b.id))
        });
        v
    }

    /// The last item in timeline order (no sort).
    pub fn last_item(&self) -> Option<&Item> {
        self.items.values().max_by(|a, b| {
            a.position
                .numeric_cmp(&b.position)
                .then_with(|| a.id.cmp(&b.id))
        })
    }

    /// Turns in timeline order.
    pub fn turns(&self) -> Vec<&Turn> {
        let mut v: Vec<&Turn> = self.turns.values().collect();
        v.sort_by(|a, b| {
            a.position
                .numeric_cmp(&b.position)
                .then_with(|| a.id.cmp(&b.id))
        });
        v
    }

    /// Items of one turn in order.
    pub fn turn_items(&self, turn: &str) -> Vec<&Item> {
        self.items()
            .into_iter()
            .filter(|i| i.turn_id.as_ref().map(|t| t.as_str()) == Some(turn))
            .collect()
    }

    /// The state as a snapshot of at most `max` items around `anchor` (the
    /// last item when it is `None` or not held), in timeline order, with the
    /// turns those items belong to. Earlier items left out make `has_more`
    /// true. `from_snapshot` of it gives these items back.
    pub fn to_snapshot_around(&self, anchor: Option<&str>, max: usize) -> ConversationSnapshot {
        let items = self.items();
        let n = items.len();
        let at = anchor
            .and_then(|a| items.iter().position(|i| i.id.as_str() == a))
            .unwrap_or(n.saturating_sub(1));
        // Half after the anchor at most, the rest before it; fewer before it
        // than that leaves more after it.
        let max = max.min(n);
        let end = (at + 1 + n.saturating_sub(at + 1).min(max / 2)).min(n);
        let start = end.saturating_sub(max);
        let end = (start + max).min(n);
        let kept: Vec<Item> = items[start..end].iter().map(|i| (*i).clone()).collect();
        let turn_ids: BTreeSet<&TurnId> = kept.iter().filter_map(|i| i.turn_id.as_ref()).collect();
        let turns = self.turns().into_iter().filter(|t| turn_ids.contains(&t.id)).cloned().collect();
        ConversationSnapshot {
            conversation: self.conversation.clone(),
            revision: self.revision.clone(),
            info: self.info.clone(),
            live: self.live.clone(),
            capabilities: self.capabilities.clone(),
            turns,
            items: kept,
            page: PageInfo {
                has_more: self.page.has_more || start > 0,
                ..self.page.clone()
            },
        }
    }

    /// Whether the agent is asking this request now.
    pub fn is_pending(&self, request: &str) -> bool {
        self.live
            .as_ref()
            .and_then(|l| l.request(request))
            .is_some()
    }
}

/// One intent this client sent.
#[derive(Debug, Clone, PartialEq)]
pub struct OutboxEntry {
    pub command_id: CommandId,
    pub conversation_id: ConversationId,
    pub intent: AgentIntent,
    /// Latest journal record; `None` until the first one arrives.
    pub command: Option<Command>,
    pub answer: Option<AnswerResult>,
    /// The conversation as it was when the intent was sent: generation and
    /// the position of its last item. A prompt is shown by a user message
    /// after that point.
    after: (String, Option<Position>),
    /// The user message that shows this prompt, once found.
    pub shown_by: Option<ItemId>,
    /// A delivered prompt the agent holds now (its `live.queue` shows it):
    /// `Queued` until the turn ends, `Steer` until the turn's next opening
    /// (after the agent's own steer gesture). `None`: not held, or the
    /// agent's queue cannot be seen (03.03 §9).
    pub queue: Option<Delivery>,
    /// A delivered prompt the conversation does not show although the
    /// agent worked after it and now waits, and the agent holds it no more:
    /// it may have been dropped or changed in the terminal. Still settled
    /// if the record shows it later; the user may dismiss it.
    pub unseen: bool,
    /// The client stopped following the command before its record was
    /// final (03.03 §9): why, as the client library's reason word
    /// (`source_lost`, `limit_passed`, `machine_removed`,
    /// `client_stopped`). "Couldn't confirm delivery": held, neither
    /// failed nor removed; settled like a delivered intent if the record
    /// shows it, else retried or dismissed by the user. Cleared by a
    /// final record arriving later.
    pub unconfirmed: Option<String>,
    /// The agent was seen working since this prompt was delivered, or the
    /// record shows a turn that began after the send and ended.
    saw_working: bool,
    seq: u64,
}

impl OutboxEntry {
    /// The latest journal state.
    pub fn state(&self) -> Option<&CommandState> {
        self.command.as_ref().map(|c| &c.state)
    }

    /// What the journal says, in the client's terms.
    pub fn receipt(&self) -> Receipt {
        self.command.as_ref().map_or(Receipt::Pending, Receipt::of)
    }

    /// Yahui does not know whether the agent got it: show "Result unknown"
    /// with Check status; never resend.
    pub fn is_unknown(&self) -> bool {
        self.state() == Some(&CommandState::OutcomeUnknown)
    }

    /// Whether the agent's state may settle it: delivered, or unconfirmed
    /// (the record may still show it).
    fn settles(&self) -> bool {
        self.state() == Some(&CommandState::Submitted) || self.unconfirmed.is_some()
    }
}

/// The prompt text as a matching user message must show it: line endings
/// normalised, surrounding white space removed.
pub fn normalised_prompt(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n").trim().to_owned()
}

/// Whether a prompt's text runs one of the agent's own commands: the first
/// non-blank character is `!` (a shell escape), or `/` followed by a word
/// with no further `/` (`/model`, `/skill:pdf`; `/home/x is broken` is a
/// message). Such a prompt is not recorded as a user message by the agents
/// (a template or skill is recorded expanded), so the outbox lets it go
/// once it is delivered.
pub fn is_command_text(text: &str) -> bool {
    let t = text.trim_start();
    if t.starts_with('!') {
        return true;
    }
    match t.strip_prefix('/') {
        Some(rest) => !rest.split(char::is_whitespace).next().unwrap_or("").contains('/'),
        None => false,
    }
}

/// The command a command text runs, as its agents name it in a command
/// row: `/goal` for `/goal pause`, `!` for a shell escape.
fn command_word(text: &str) -> String {
    let t = text.trim_start();
    if t.starts_with('!') {
        return "!".into();
    }
    t.split(char::is_whitespace).next().unwrap_or("").to_owned()
}

/// Whether a command row is the agent's record of `word` (with or without
/// its slash; a shell row for `!`).
fn echoes_command(c: &super::item::CommandEcho, word: &str) -> bool {
    if word == "!" {
        return c.name == "!" || c.shell == Some(true);
    }
    c.name.trim_start_matches('/') == word.trim_start_matches('/')
}

/// Whether an item came after what the conversation held when the intent
/// was sent (same generation: by position; a new generation: every item).
fn after_sent(after: &(String, Option<Position>), generation: &str, it: &Item) -> bool {
    began_after(after, generation, &it.position)
}

/// Whether `position` lies after what the conversation held when the intent
/// was sent (see [`after_sent`]).
fn began_after(after: &(String, Option<Position>), generation: &str, position: &Position) -> bool {
    match after {
        (g, Some(pos)) if g == generation => position.numeric_cmp(pos) == Ordering::Greater,
        _ => true,
    }
}

/// Whether a user message shows exactly this (normalised) prompt text: its
/// text blocks joined equal it; a body by reference has its size. A prompt
/// with attachments: the message carries one of them (the source showed
/// the echo with its attachment blocks) and the text equals; or, when the
/// source could not tell, the text starts with the prompt's and goes on
/// with the lead-in of the paths the source appended (`Attached files:`),
/// white space collapsed: an agent that takes attached paths as images
/// rewrites the white space around them (Claude Code: one line break where
/// a blank line was typed).
fn shows_text(m: &UserMessage, want: &str, attachments: &[super::AttachmentId]) -> bool {
    if !attachments.is_empty() {
        let has = m.blocks.iter().any(|b| match b {
            Block::File(f) => f.attachment_id.as_ref().is_some_and(|a| attachments.contains(a)),
            Block::Image(i) => i.attachment_id.as_ref().is_some_and(|a| attachments.contains(a)),
            _ => false,
        });
        let text: Vec<&str> = m
            .blocks
            .iter()
            .filter_map(|b| match b {
                Block::Text { body } => body.text.as_deref(),
                _ => None,
            })
            .collect();
        let text = normalised_prompt(&text.join("\n"));
        if has {
            return text == want;
        }
        let lead = crate::attachment::ATTACHED_FILES_LEAD;
        let want = squash(want);
        let appended = |t: &str| squash(t).strip_prefix(want.as_str()).is_some_and(|r| r.trim_start().starts_with(lead));
        if appended(&text) {
            return true;
        }
        // Images the agent took as image inputs (Codex's pastes; Claude
        // Code's image path in the text): its record puts `[Image #n]`
        // placeholders before the text and carries the images.
        let images = m.blocks.iter().any(|b| matches!(b, Block::Image(_)));
        let mut bare = text.as_str();
        while let Some(rest) = bare
            .strip_prefix("[Image #")
            .and_then(|r| r.split_once(']'))
            .filter(|(n, _)| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()))
        {
            bare = rest.1.trim_start();
        }
        return images && (squash(bare) == want || appended(bare));
    }
    let mut inline = String::new();
    let mut by_ref: u64 = 0;
    let mut any_ref = false;
    for b in &m.blocks {
        let body = match b {
            Block::Text { body } | Block::Paste { body } => body,
            _ => continue,
        };
        match (&body.text, &body.content) {
            (Some(t), _) => {
                if !inline.is_empty() {
                    inline.push('\n');
                }
                inline.push_str(t);
            }
            (None, Some(c)) => {
                any_ref = true;
                by_ref += c.size;
            }
            _ => {}
        }
    }
    if any_ref {
        // Only the size of a body by reference is known here.
        (by_ref + inline.len() as u64).abs_diff(want.len() as u64) <= 2
    } else {
        normalised_prompt(&inline) == want
    }
}

/// White space collapsed (a screen wraps and pads what it shows).
fn squash(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Whether a held message as the agent shows it (`shown`) is the prompt
/// `want` (both squashed): the same, or its start where the agent cut a
/// long one (at least 16 characters shown).
/// Whether a held message's text as the agent shows it (`live.queue`, a
/// screen row) is the prompt `want` (white space aside; a long one may be
/// cut short on screen).
pub fn held_text_matches(shown: &str, want: &str) -> bool {
    shows_queued(&squash(shown), &squash(want))
}

fn shows_queued(shown: &str, want: &str) -> bool {
    shown == want || (shown.chars().count() >= 16 && want.starts_with(shown.trim_end_matches(['…', '.'])))
}

/// The agent's held messages (`live.queue`) paired with the prompts it may
/// hold (delivered, not shown by the record; `order`: send order), at most
/// one to one, as the chat page pairs them: a held message that names its
/// command pairs with that prompt only; one that names none is weaker
/// evidence and pairs by its exact text (white space collapsed, no prefix)
/// with the earliest prompt not paired yet. Only `queued` and `steer` are
/// held messages. Command id → how it is held.
fn held_pairs(order: &[&mut OutboxEntry], queue: &[QueueEntry]) -> std::collections::HashMap<CommandId, Delivery> {
    let mut out = std::collections::HashMap::new();
    let prompts: Vec<(&CommandId, String)> = order
        .iter()
        .filter(|e| e.shown_by.is_none() && e.state() == Some(&CommandState::Submitted))
        .filter_map(|e| match &e.intent {
            AgentIntent::Prompt(p) => Some((&e.command_id, squash(&normalised_prompt(&p.text)))),
            _ => None,
        })
        .collect();
    let held = || queue.iter().filter_map(|q| match &q.delivery {
        Some(d @ (Delivery::Queued | Delivery::Steer)) => Some((q, d)),
        _ => None,
    });
    for (q, d) in held() {
        let Some(id) = &q.command_id else { continue };
        if !out.contains_key(id) && prompts.iter().any(|(p, _)| *p == id) {
            out.insert(id.clone(), d.clone());
        }
    }
    for (q, d) in held() {
        if q.command_id.is_some() {
            continue;
        }
        let Some(t) = q.text.text.as_deref().map(squash) else { continue };
        if let Some((id, _)) = prompts.iter().find(|(id, want)| !out.contains_key(*id) && *want == t) {
            out.insert((*id).clone(), d.clone());
        }
    }
    out
}

/// Whether a user message's text holds `want` (normalised) as whole lines
/// among others: prompts the agent sent on as one message.
fn holds_lines(m: &UserMessage, want: &str) -> bool {
    let text: Vec<&str> = m
        .blocks
        .iter()
        .filter_map(|b| match b {
            Block::Text { body } | Block::Paste { body } => body.text.as_deref(),
            _ => None,
        })
        .collect();
    let text = normalised_prompt(&text.join("\n"));
    let have: Vec<&str> = text.lines().collect();
    let want: Vec<&str> = want.lines().collect();
    !want.is_empty() && have.len() > want.len() && have.windows(want.len()).any(|w| w == want.as_slice())
}

/// What this client sent and still has to account for (03.03 §9):
///
/// - a delivered prompt stays until a user message the agent recorded after
///   it shows the same text, or holds it as whole lines with other prompts
///   the agent sent on together (the agent took it; that item takes its
///   place). Meanwhile it is `queue` (held by the agent, as its
///   `live.queue` shows) or, once the agent worked and waits again without
///   holding or showing it, `unseen` (dismissable; "worked": this client
///   saw it working, or the record shows a turn that began after the send
///   and ended);
///   a delivered command ([`is_command_text`]) records no user message and
///   leaves at once; an unconfirmed one settles into the agent's own
///   command row for it (a `CommandEcho` of the same command recorded after
///   it: Codex's `/goal`, Claude Code's local commands), or leaves once the
///   agent records anything after it. A delivered setting change leaves at
///   once (the chat shows its effect);
/// - a delivered stop stays while the agent still works;
/// - an answer stays until it was not sent or the agent stops asking;
/// - a refused intent stays until dismissed ("Not delivered");
/// - an unknown one stays until the user resolves it ([`Outbox::dismiss`]
///   after `command.resolve`): nothing is resent, and the same text
///   appearing in the record does not settle it;
/// - an unconfirmed one ([`Outbox::unconfirmed`]: the client stopped
///   following it without a final record) is settled by the same evidence
///   as a delivered one (a steer, edit or setting change, which leave on
///   delivery alone, stay); otherwise it stays until the user retries it
///   (a new command) or dismisses it. Never resent by itself.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Outbox {
    entries: BTreeMap<CommandId, OutboxEntry>,
    seq: u64,
    /// The last prompts that left because a user message showed them
    /// (bounded), so a caller can name the item after the entry left.
    shown: std::collections::VecDeque<(CommandId, ItemId)>,
}

/// How many settled prompts [`Outbox::shown`] remembers.
const SHOWN_KEEP: usize = 64;

impl Outbox {
    /// Starts tracking an intent sent on the conversation `state` shows.
    pub fn track(&mut self, command_id: CommandId, intent: AgentIntent, state: &ConversationState) {
        self.seq += 1;
        let after = (
            state.conversation().generation.clone(),
            state.last_item().map(|i| i.position.clone()),
        );
        self.entries.insert(
            command_id.clone(),
            OutboxEntry {
                command_id,
                conversation_id: state.conversation().id.clone(),
                intent,
                command: None,
                answer: None,
                after,
                shown_by: None,
                queue: None,
                unseen: false,
                unconfirmed: None,
                saw_working: false,
                seq: self.seq,
            },
        );
    }

    /// Takes a journal record (`command.submit` result, `command.updated`,
    /// `command.get`, `command.resolve`). Records of untracked commands are
    /// ignored.
    pub fn on_command(&mut self, c: &Command) {
        if let Some(e) = self.entries.get_mut(&c.id) {
            if let (AgentIntent::Answer(_), Some(r)) = (&e.intent, &c.result) {
                e.answer = serde_json::from_value(r.clone()).ok();
            }
            if matches!(c.state, CommandState::Submitted | CommandState::Failed | CommandState::OutcomeUnknown) {
                e.unconfirmed = None;
            }
            e.command = Some(c.clone());
        }
    }

    /// The client stopped following the command without a final record
    /// (`reason`: the client library's word). The entry is held as
    /// "Couldn't confirm delivery" until the agent's state settles it, the
    /// user retries or dismisses it, or a final record arrives. Returns
    /// whether the entry changed (untracked or already final: no).
    pub fn unconfirmed(&mut self, command_id: &str, reason: &str) -> bool {
        let Some(e) = self.entries.get_mut(command_id) else { return false };
        if matches!(e.state(), Some(CommandState::Submitted | CommandState::Failed | CommandState::OutcomeUnknown)) || e.unconfirmed.as_deref() == Some(reason) {
            return false;
        }
        e.unconfirmed = Some(reason.to_owned());
        true
    }

    /// Puts back an entry taken out with [`Outbox::dismiss`] (a retry that
    /// could not be submitted).
    pub fn put_back(&mut self, e: OutboxEntry) {
        self.entries.insert(e.command_id.clone(), e);
    }

    /// Drops what the agent's state now accounts for (see the type docs)
    /// and updates what a pending prompt's state is (held, unseen). Returns
    /// whether anything a client shows changed.
    pub fn settle(&mut self, state: &ConversationState) -> bool {
        let shown_before = self.signature();
        let conv = state.conversation().id.clone();
        let generation = state.conversation().generation.clone();
        // Prompts in the order they were sent, each claiming its own item.
        let mut order: Vec<(u64, CommandId)> = self
            .entries
            .values()
            .filter(|e| e.conversation_id == conv)
            .map(|e| (e.seq, e.command_id.clone()))
            .collect();
        order.sort();
        let mut claimed: BTreeSet<ItemId> = self
            .entries
            .values()
            .filter_map(|e| e.shown_by.clone())
            .chain(self.shown.iter().map(|(_, i)| i.clone()))
            .collect();
        // The first item in timeline order that matches, without sorting
        // every item (this runs on every patch while anything is pending).
        let first = |f: &dyn Fn(&Item) -> bool| state.item_values().filter(|it| f(it)).min_by(|a, b| timeline(a, b));
        for (_, id) in order {
            let e = self.entries.get_mut(&id).expect("listed");
            let AgentIntent::Prompt(p) = &e.intent else {
                continue;
            };
            if e.shown_by.is_some() || !e.settles() {
                continue;
            }
            // A command settles into the agent's own record of it: its command row.
            if is_command_text(&p.text) {
                let word = command_word(&p.text);
                let found = first(&|it| {
                    after_sent(&e.after, &generation, it)
                        && !claimed.contains(&it.id)
                        && matches!(&it.body, ItemBody::Command(c) if echoes_command(c, &word))
                });
                if let Some(it) = found {
                    claimed.insert(it.id.clone());
                    e.shown_by = Some(it.id.clone());
                }
                continue;
            }
            let want = normalised_prompt(&p.text);
            let found = first(&|it| {
                let after = match &e.after {
                    (g, Some(pos)) if *g == generation => {
                        it.position.numeric_cmp(pos) == Ordering::Greater
                    }
                    _ => true,
                };
                after
                    && !claimed.contains(&it.id)
                    && matches!(&it.body, ItemBody::UserMessage(m) if shows_text(m, &want, &p.attachments))
            });
            if let Some(it) = found {
                claimed.insert(it.id.clone());
                e.shown_by = Some(it.id.clone());
            }
        }
        // Prompts the agent sent on together, as one user message whose
        // lines hold each one's (agy's alt+m and its queue: observed
        // 1.5.18): each settles by that message, which no prompt claimed
        // whole.
        for e in self.entries.values_mut() {
            let AgentIntent::Prompt(p) = &e.intent else { continue };
            if e.conversation_id != conv || e.shown_by.is_some() || !e.settles() || is_command_text(&p.text) || !p.attachments.is_empty() {
                continue;
            }
            let want = normalised_prompt(&p.text);
            let found = first(&|it| {
                let after = match &e.after {
                    (g, Some(pos)) if *g == generation => it.position.numeric_cmp(pos) == Ordering::Greater,
                    _ => true,
                };
                after && !claimed.contains(&it.id) && matches!(&it.body, ItemBody::UserMessage(m) if holds_lines(m, &want))
            });
            if let Some(it) = found {
                e.shown_by = Some(it.id.clone());
            }
        }
        // What the agent holds, and what it shows nowhere.
        let live = state.live();
        let working = live.is_some_and(|l| l.activity.state == ActivityState::Working);
        let queue = live.map(|l| l.queue.as_slice()).unwrap_or(&[]);
        // Where the last ended turn began: one that began after a send shows
        // in the record that the agent worked after it, for a client that did
        // not see it work (closed, in the background, watching again).
        let last_ended = state
            .turns
            .values()
            .filter(|t| t.state == TurnState::Ended)
            .map(|t| &t.position)
            .max_by(|a, b| a.numeric_cmp(b));
        let mut order: Vec<&mut OutboxEntry> = self.entries.values_mut().filter(|e| e.conversation_id == conv).collect();
        order.sort_by_key(|e| e.seq);
        let held = held_pairs(&order, queue);
        for e in order {
            let AgentIntent::Prompt(p) = &e.intent else { continue };
            if e.shown_by.is_some() || e.state() != Some(&CommandState::Submitted) {
                e.queue = None;
                e.unseen = false;
                continue;
            }
            e.queue = held.get(&e.command_id).cloned();
            if working || last_ended.is_some_and(|pos| began_after(&e.after, &generation, pos)) {
                e.saw_working = true;
            }
            e.unseen = e.saw_working && !working && e.queue.is_none() && !is_command_text(&p.text);
        }
        for e in self.entries.values() {
            if let (Some(item), true) = (&e.shown_by, e.settles()) {
                if self.shown.len() == SHOWN_KEEP {
                    self.shown.pop_front();
                }
                self.shown.push_back((e.command_id.clone(), item.clone()));
            }
        }
        let working = state
            .live()
            .is_some_and(|l| l.activity.state == ActivityState::Working);
        self.entries.retain(|_, e| {
            if e.conversation_id != conv {
                return true;
            }
            // Unconfirmed: settled by the same evidence as delivered; what
            // leaves on delivery alone (steer, edit, setting) stays held.
            let journal = match (&e.intent, &e.unconfirmed) {
                (AgentIntent::Steer(_) | AgentIntent::EditQueued(_) | AgentIntent::Setting(_) | AgentIntent::VerifySession(_), Some(_)) => return true,
                (_, Some(_)) => Some(&CommandState::Submitted),
                (_, None) => e.state(),
            };
            match (&e.intent, journal) {
                (AgentIntent::Answer(a), Some(CommandState::Submitted)) => {
                    let not_sent = e
                        .answer
                        .as_ref()
                        .is_some_and(|r| r.outcome == AnswerOutcome::NotSent);
                    !not_sent && state.is_pending(a.request_id.as_str())
                }
                // A command leaves once delivered: the agent records no user
                // message for it, and many commands (a picker closed without
                // a choice, a panel) leave no trace at all, so nothing later
                // could settle it.
                (AgentIntent::Prompt(p), Some(CommandState::Submitted)) if is_command_text(&p.text) && e.unconfirmed.is_none() => false,
                // Unconfirmed (delivery not known): it leaves on the agent's
                // evidence: its command row, or anything recorded after it.
                (AgentIntent::Prompt(p), Some(CommandState::Submitted)) if is_command_text(&p.text) => {
                    let later = state.item_values().any(|it| after_sent(&e.after, &generation, it) && !claimed.contains(&it.id));
                    e.shown_by.is_none() && !later
                }
                (AgentIntent::Prompt(_), Some(CommandState::Submitted)) => e.shown_by.is_none(),
                (AgentIntent::Setting(_), Some(CommandState::Submitted)) => false,
                // The held messages' own entries say what it did.
                (AgentIntent::Steer(_), Some(CommandState::Submitted)) => false,
                // The client takes the messages it got back out of the outbox.
                (AgentIntent::EditQueued(_), Some(CommandState::Submitted)) => false,
                // Its result says what it bound; the binding is the catalog's.
                (AgentIntent::VerifySession(_), Some(CommandState::Submitted)) => false,
                (AgentIntent::Interrupt(_), Some(CommandState::Submitted)) => working,
                _ => true,
            }
        });
        self.signature() != shown_before
    }

    /// What a client shows of the outbox (entries, receipts, held state).
    fn signature(&self) -> Vec<(CommandId, Option<CommandState>, Option<Delivery>, bool, Option<String>)> {
        self.entries().map(|e| (e.command_id.clone(), e.state().cloned(), e.queue.clone(), e.unseen, e.unconfirmed.clone())).collect()
    }

    /// The user message that showed a delivered prompt which has left the
    /// outbox (the last [`SHOWN_KEEP`] are remembered).
    pub fn shown(&self, command_id: &str) -> Option<&ItemId> {
        self.shown.iter().rev().find(|(c, _)| c.as_str() == command_id).map(|(_, i)| i)
    }

    /// The user acknowledged a refused or unknown entry (for an unknown one,
    /// after `command.resolve`).
    pub fn dismiss(&mut self, command_id: &str) -> Option<OutboxEntry> {
        self.entries.remove(command_id)
    }

    pub fn get(&self, command_id: &str) -> Option<&OutboxEntry> {
        self.entries.get(command_id)
    }

    /// Entries in the order they were sent.
    pub fn entries(&self) -> impl Iterator<Item = &OutboxEntry> {
        let mut v: Vec<&OutboxEntry> = self.entries.values().collect();
        v.sort_by_key(|e| e.seq);
        v.into_iter()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The answer in flight for a request, if any ("· not confirmed").
    pub fn answer_for(&self, request: &str) -> Option<&OutboxEntry> {
        self.entries.values().find(
            |e| matches!(&e.intent, AgentIntent::Answer(a) if a.request_id.as_str() == request),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::content::MediaBlock;

    fn image() -> Block {
        Block::Image(MediaBlock {
            content: None,
            mime: None,
            name: None,
            width: None,
            height: None,
            path: Some("/tmp/copy.png".into()),
            size: None,
            attachment_id: None,
        })
    }

    #[test]
    fn an_unmatched_echo_with_image_inputs_settles() {
        let ids = vec![crate::agent::AttachmentId::from("att_1".to_owned())];
        let m = |blocks: Vec<Block>| UserMessage {
            blocks,
            delivery: None,
            command_id: None,
        };
        // Codex's record: placeholders, the text, the image inputs.
        assert!(shows_text(
            &m(vec![
                Block::text("[Image #1] [Image #2] look".to_owned()),
                image(),
                image()
            ]),
            "look",
            &ids
        ));
        assert!(shows_text(
            &m(vec![
                Block::text("[Image #1] look\n\nAttached files:\n/tmp/n.txt".to_owned()),
                image()
            ]),
            "look",
            &ids
        ));
        assert!(shows_text(
            &m(vec![Block::text("[Image #1]".to_owned()), image()]),
            "",
            &ids
        ));
        // Paths only, unmatched by the source: the prompt, then the lead-in and the paths.
        assert!(shows_text(&m(vec![Block::text("look\n\nAttached files:\n/tmp/n.txt".to_owned())]), "look", &ids));
        assert!(shows_text(&m(vec![Block::text("Attached files:\n/tmp/n.txt".to_owned())]), "", &ids));
        // A longer message that merely starts with the prompt is not its echo.
        assert!(!shows_text(&m(vec![Block::text("look again later".to_owned())]), "look", &ids));
        assert!(!shows_text(&m(vec![Block::text("[Image #1] look again".to_owned()), image()]), "look", &ids));
        // Without an image input, placeholders are the user's own text.
        assert!(!shows_text(
            &m(vec![Block::text("[Image #1] look".to_owned())]),
            "look",
            &ids
        ));
        assert!(!shows_text(
            &m(vec![Block::text("[Image #1] other".to_owned()), image()]),
            "look",
            &ids
        ));
    }

    /// Claude Code took the image path Yahui typed as an image: the
    /// placeholder before the text, the path gone, a single line break where
    /// a blank line was typed (before the lead-in, observed; between the
    /// user's paragraphs, the same rule assumed).
    #[test]
    fn an_echo_whose_white_space_the_agent_rewrote_settles() {
        let ids = vec![crate::agent::AttachmentId::from("att_1".to_owned())];
        let m = |text: &str| UserMessage {
            blocks: vec![Block::text(text.to_owned()), image()],
            delivery: None,
            command_id: None,
        };
        let want = "First part of the note.\n\nSecond part of the note.";
        assert!(shows_text(&m("[Image #10]First part of the note.\n\nSecond part of the note.\nAttached files:"), want, &ids));
        assert!(shows_text(&m("[Image #10]First part of the note.\nSecond part of the note.\nAttached files:"), want, &ids));
        assert!(shows_text(&m("[Image #10]First part of the note.\nSecond part of the note."), want, &ids));
        assert!(!shows_text(&m("[Image #10]First part of the note.\nAnother part.\nAttached files:"), want, &ids));
        assert!(!shows_text(&m("[Image #10]First part of the note.\nSecond part of the note. More\nAttached files:"), want, &ids));
    }

    fn conversation(items: serde_json::Value, turns: serde_json::Value, activity: &str) -> ConversationState {
        let s = serde_json::json!({
            "conversation": {"id": "conv-u", "machine_id": "m", "agent": {"kind": "claude"}, "generation": "g1", "terminal_id": "term-1", "binding": "b"},
            "revision": "1",
            "info": {},
            "live": {"activity": {"state": activity, "observed_at": "2026-01-02T03:04:05Z", "freshness": "live"}},
            "capabilities": {"available": ["prompt.submit"]},
            "turns": turns,
            "items": items,
            "page": {"has_more": false, "index_state": "ready"},
        });
        ConversationState::from_snapshot(serde_json::from_value(s).unwrap()).unwrap()
    }

    fn user(id: &str, position: &str, turn: &str, text: &str) -> serde_json::Value {
        serde_json::json!({"id": id, "position": position, "revision": "1", "turn_id": turn, "kind": "user_message",
            "blocks": [{"type": "text", "body": {"text": text}}]})
    }

    fn turn(id: &str, position: &str, state: &str) -> serde_json::Value {
        serde_json::json!({"id": id, "position": position, "revision": "1", "state": state})
    }

    /// A prompt the record never shows reads `unseen` once a turn that began
    /// after it has ended, also for a client that never saw the agent work
    /// (it watched again only after the turn).
    #[test]
    fn a_prompt_the_record_passed_by_is_unseen_without_seeing_the_agent_work() {
        let before = conversation(serde_json::json!([user("i1", "100", "t1", "earlier")]), serde_json::json!([turn("t1", "100", "ended")]), "idle");
        let mut ob = Outbox::default();
        let intent = AgentIntent::Prompt(super::super::intent::PromptSubmit { text: "tidy up".into(), attachments: vec![], delivery: None, force: false });
        ob.track(CommandId::new("p1"), intent, &before);
        let delivered: Command = serde_json::from_value(serde_json::json!({
            "id": "p1", "kind": "prompt.submit", "state": "submitted",
            "created_at": "2026-01-02T03:04:05Z", "dispatch_deadline": "2026-01-02T03:04:05Z", "updated_at": "2026-01-02T03:04:05Z",
            "target": {"terminal_id": "term-1"}, "result": {}, "error": null
        }))
        .unwrap();
        ob.on_command(&delivered);
        ob.settle(&before);
        assert!(!ob.get("p1").unwrap().unseen, "the turn that ended began before the send");
        // The record shows another message (or this one in a form not matched); its turn runs.
        let items = serde_json::json!([user("i1", "100", "t1", "earlier"), user("i2", "200", "t2", "something else")]);
        ob.settle(&conversation(items.clone(), serde_json::json!([turn("t1", "100", "ended"), turn("t2", "200", "running")]), "idle"));
        assert!(!ob.get("p1").unwrap().unseen, "the later turn has not ended");
        let ended = serde_json::json!([turn("t1", "100", "ended"), turn("t2", "200", "ended")]);
        assert!(ob.settle(&conversation(items.clone(), ended.clone(), "idle")));
        assert!(ob.get("p1").unwrap().unseen, "a turn that began after the send ended; the agent waits");
        ob.settle(&conversation(items, ended, "working"));
        assert!(!ob.get("p1").unwrap().unseen, "the agent works again");
        // A late record still settles it.
        let items = serde_json::json!([user("i1", "100", "t1", "earlier"), user("i2", "200", "t2", "something else"), user("i3", "300", "t3", "tidy up")]);
        ob.settle(&conversation(items, serde_json::json!([turn("t1", "100", "ended"), turn("t2", "200", "ended"), turn("t3", "300", "ended")]), "idle"));
        assert!(ob.get("p1").is_none());
    }

    /// Held while the machine is unreachable: the items, turns, revision and
    /// the activity as last received, the activity stale, every intent off
    /// with `unreachable`; the next snapshot puts the source's state back.
    #[test]
    fn a_conversation_held_while_unreachable_keeps_what_it_had_and_turns_stale() {
        let items = serde_json::json!([user("i1", "100", "t1", "hello")]);
        let turns = serde_json::json!([turn("t1", "100", "running")]);
        let mut s = conversation(items.clone(), turns.clone(), "working");
        assert!(!s.held_unreachable());
        s.hold_unreachable();
        assert!(s.held_unreachable());
        assert_eq!(s.item_count(), 1);
        assert!(s.turn("t1").is_some());
        assert_eq!(s.revision().to_string(), "1");
        let a = &s.live().unwrap().activity;
        assert_eq!(a.state, ActivityState::Working);
        assert_eq!(a.freshness, crate::catalog::Freshness::Stale);
        assert_eq!(a.observed_at.to_string(), "2026-01-02T03:04:05Z");
        assert_eq!(s.capabilities().reason("prompt.submit"), Some(super::super::session::UnavailableReason::Unreachable));
        assert!(!s.capabilities().allows("prompt.submit"));
        let again = conversation(items, turns, "working");
        assert!(!again.held_unreachable());
        assert!(again.capabilities().allows("prompt.submit"));
    }

    /// Cut around an item: at most `max` items in timeline order, half after
    /// it at most, with only their turns; earlier items left out say
    /// `has_more`. No anchor: the end.
    #[test]
    fn a_snapshot_around_an_item_keeps_its_neighbours_and_their_turns() {
        let items: Vec<_> = (1..=10).map(|i| user(&format!("i{i}"), &format!("{}", i * 100), &format!("t{i}"), "x")).collect();
        let turns: Vec<_> = (1..=10).map(|i| turn(&format!("t{i}"), &format!("{}", i * 100), "ended")).collect();
        let s = conversation(serde_json::json!(items), serde_json::json!(turns), "idle");
        let ids = |c: &ConversationSnapshot| c.items.iter().map(|i| i.id.to_string()).collect::<Vec<_>>();
        let c = s.to_snapshot_around(Some("i5"), 4);
        assert_eq!(ids(&c), ["i4", "i5", "i6", "i7"]);
        assert_eq!(c.turns.iter().map(|t| t.id.to_string()).collect::<Vec<_>>(), ["t4", "t5", "t6", "t7"]);
        assert!(c.page.has_more);
        assert_eq!(ids(&s.to_snapshot_around(None, 3)), ["i8", "i9", "i10"]);
        assert_eq!(ids(&s.to_snapshot_around(Some("i2"), 4)), ["i1", "i2", "i3", "i4"], "fewer before: more after");
        let whole = s.to_snapshot_around(Some("gone"), 50);
        assert_eq!(whole.items.len(), 10);
        assert!(!whole.page.has_more);
        assert_eq!(ConversationState::from_snapshot(whole).unwrap(), s);
    }
}
