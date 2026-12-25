//! The brand-free projection a reader builds: items, turns, session info and
//! the facts the live state is made of, with revisions and change tracking.
//! Readers feed it record by record; the follower drains the changes into
//! patches.
//!
//! Identity: item and turn ids come from the reader (native ids: record
//! uuid, message id, call id, entry id), so a re-read gives the same ids.
//! Positions come from the byte offset of the first record that produced the
//! item (`offset * 256 + n` for the n-th item of one record), so they are
//! stable across re-reads of an append-only file and never change when the
//! item is revised.

use crate::content::{self, body_for, Locator, Render};
use serde_json::Value;
use std::borrow::Borrow;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use yahui_protocol::agent::{
    AuthState, AutoContinue, Body, ContentId, Goal, Item, ItemBody, ItemId, LimitState, MediaBlock, Plan, QueueEntry, RetryState, Schedule,
    SessionInfo, SettingCategory, Task, TaskKind, TaskState, ToolCall, ToolDisplay, ToolState, Turn, TurnId, TurnOrigin, TurnOriginKind,
    TurnState, TurnSummary, Unsupported, PREVIEW_MAX_BYTES,
};
use yahui_protocol::{Position, Revision};

/// How long past its time a one-shot schedule with no firing record stays listed.
pub const SCHEDULE_GRACE_MS: i64 = 10 * 60 * 1000;

/// One record being projected.
pub struct Rec<'a> {
    pub offset: u64,
    pub len: u32,
    pub value: &'a Value,
    next_sub: std::cell::Cell<u64>,
}

impl<'a> Rec<'a> {
    pub fn new(offset: u64, len: u32, value: &'a Value) -> Self {
        Rec {
            offset,
            len,
            value,
            next_sub: std::cell::Cell::new(0),
        }
    }

    /// The position for the next new item of this record.
    pub fn pos(&self) -> u64 {
        let n = self.next_sub.get();
        self.next_sub.set((n + 1).min(255));
        self.offset * 256 + n
    }

    /// A string field.
    pub fn str(&self, pointer: &str) -> Option<&'a str> {
        content::at(self.value, pointer).as_str()
    }

    pub fn u64(&self, pointer: &str) -> Option<u64> {
        let v = content::at(self.value, pointer);
        v.as_u64().or_else(|| v.as_f64().map(|f| f.max(0.0) as u64))
    }

    pub fn get(&self, pointer: &str) -> &'a Value {
        content::at(self.value, pointer)
    }
}

/// What the live state is made of, as far as records tell it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Facts {
    pub plan: Option<Plan>,
    /// Tasks by id, in launch order of their key.
    pub tasks: BTreeMap<String, Task>,
    /// The tasks the record ends without listing them, by id: their final
    /// state and its time. Work whose start is in another conversation's
    /// record (a sub-agent's background shell, which starts in the
    /// sub-agent's own record while the parent's records its end too), or
    /// whose end was read before its start (a shell that ended before its
    /// launch result was written). Whoever lists such a task takes it as
    /// ended (03.03 §7.1).
    pub unlisted_ends: BTreeMap<String, (TaskState, Option<String>)>,
    pub queue: Vec<QueueEntry>,
    pub goal: Option<Goal>,
    pub compacting: bool,
    pub retry: Option<RetryState>,
    pub limit: Option<LimitState>,
    /// When the record set the limit's wait (`scheduled` or
    /// `awaiting_user`; Unix ms): the time of the record that said so. Not
    /// on the wire: a wait set before the bound process started is not
    /// that process's ([`Facts::live_limit`]).
    pub limit_wait_at: Option<i64>,
    /// The limit's `resets_at` has passed by this machine's clock: kept by
    /// the adapter's settle step, which runs on every poll, so a limit whose
    /// wait is dropped ends at its reset ([`Facts::live_limit`]).
    pub limit_reset_passed: bool,
    /// The agent needs a sign-in: its last turn failed on an auth error
    /// and nothing since shows it signed in (03.03 §7).
    pub auth: Option<AuthState>,
    /// Wakeups and schedules the conversation's own tool calls set up.
    pub schedules: Vec<Schedule>,
    /// The agent's version as its record states it (Codex `cli_version`).
    pub agent_version: Option<String>,
    /// The latest answer of the agent to its own setting command that
    /// refused the change. Not on the wire: `setting.set` returns it
    /// (`agent_refused`, `SettingResult.message`).
    pub setting_refused: Option<SettingRefusal>,
}

/// The agent answered its own command for a setting with a refusal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingRefusal {
    pub category: SettingCategory,
    /// What the agent said: one line, bounded.
    pub message: String,
    /// The time of the record that holds the answer.
    pub observed_at: Option<String>,
}

impl Facts {
    /// The usage limit as the process that started at `process_start`
    /// (Unix ms; `None`: not known) holds it. A wait (`scheduled`,
    /// `awaiting_user`) set before that process started was its
    /// predecessor's and does not outlive it: the limit is then one with no
    /// wait state (`unknown`, no `continues_at`), over at its reset.
    pub fn live_limit(&self, process_start: Option<i64>) -> Option<LimitState> {
        let l = self.limit.as_ref()?;
        let waits = matches!(l.auto_continue, Some(AutoContinue::Scheduled | AutoContinue::AwaitingUser));
        let before = self.limit_wait_at.zip(process_start).is_some_and(|(at, start)| at < start);
        if !(waits && before) {
            return Some(l.clone());
        }
        if self.limit_reset_passed {
            return None;
        }
        Some(LimitState { auto_continue: Some(AutoContinue::Indeterminate), continues_at: None, ..l.clone() })
    }
}

/// What changed since the last drain.
#[derive(Debug, Clone, Default)]
pub struct Changes {
    pub base_revision: u64,
    pub revision: u64,
    pub items: Vec<Item>,
    pub turns: Vec<Turn>,
    pub removed_items: Vec<ItemId>,
    pub info: Option<SessionInfo>,
    pub facts: bool,
}

impl Changes {
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
            && self.turns.is_empty()
            && self.removed_items.is_empty()
            && self.info.is_none()
            && !self.facts
    }
}

#[derive(Debug, Default)]
pub struct Projection {
    generation: String,
    revision: u64,
    items: HashMap<ItemId, (u64, Item)>,
    order: BTreeSet<(u64, ItemId)>,
    turns: HashMap<TurnId, (u64, Turn)>,
    turn_order: BTreeSet<(u64, TurnId)>,
    turn_items: HashMap<TurnId, Vec<ItemId>>,
    current_turn: Option<TurnId>,
    info: SessionInfo,
    info_dirty: bool,
    facts: Facts,
    facts_dirty: bool,
    contents: HashMap<ContentId, Locator>,
    dirty_items: BTreeSet<ItemId>,
    dirty_turns: BTreeSet<TurnId>,
    removed: Vec<ItemId>,
}

fn position(p: u64) -> Position {
    Position::from(p)
}

impl Projection {
    pub fn new(generation: impl Into<String>) -> Self {
        Projection {
            generation: generation.into(),
            ..Default::default()
        }
    }

    pub fn generation(&self) -> &str {
        &self.generation
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    // -----------------------------------------------------------------
    // Items

    pub fn item(&self, id: &(impl Borrow<str> + ?Sized)) -> Option<&Item> {
        self.items.get(id.borrow()).map(|(_, i)| i)
    }

    pub fn has(&self, id: &(impl Borrow<str> + ?Sized)) -> bool {
        self.items.contains_key(id.borrow())
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Creates or replaces an item. A replaced item keeps its position, turn
    /// and creation time.
    pub fn upsert(&mut self, id: impl Into<ItemId>, pos: u64, created_at: Option<&str>, body: ItemBody) {
        let id = id.into();
        if let Some((_, it)) = self.items.get_mut(&id) {
            if it.body != body {
                it.body = body;
                self.dirty_items.insert(id.clone());
                if let Some(t) = it.turn_id.clone() {
                    self.dirty_turns.insert(t);
                }
            }
            return;
        }
        let turn_id = self.current_turn.clone();
        let item = Item {
            id: id.clone(),
            position: position(pos),
            revision: Revision::from(0),
            turn_id: turn_id.clone(),
            created_at: created_at.map(str::to_owned),
            head: false,
            body,
        };
        if let Some(t) = &turn_id {
            self.turn_items.entry(t.clone()).or_default().push(id.clone());
            self.dirty_turns.insert(t.clone());
        }
        self.order.insert((pos, id.clone()));
        self.items.insert(id.clone(), (pos, item));
        self.dirty_items.insert(id);
    }

    /// Creates an item in a given (earlier) turn instead of the current one:
    /// a record that names the turn it belongs to and arrives after that
    /// turn ended (a background command finishing after an interrupt).
    pub fn upsert_in_turn(&mut self, id: impl Into<ItemId>, pos: u64, created_at: Option<&str>, body: ItemBody, turn: &TurnId) {
        let saved = std::mem::replace(&mut self.current_turn, Some(turn.clone()));
        self.upsert(id, pos, created_at, body);
        self.current_turn = saved;
    }

    /// Creates an item in no turn while a turn runs: a record beside the
    /// conversation (a side question) that does not belong to the turn.
    pub fn upsert_outside_turn(&mut self, id: impl Into<ItemId>, pos: u64, created_at: Option<&str>, body: ItemBody) {
        let saved = self.current_turn.take();
        self.upsert(id, pos, created_at, body);
        self.current_turn = saved;
    }

    /// Changes an item in place; marks it changed only when it changed.
    pub fn update(&mut self, id: &(impl Borrow<str> + ?Sized), f: impl FnOnce(&mut ItemBody)) -> bool {
        let Some((_, it)) = self.items.get_mut(id.borrow()) else {
            return false;
        };
        let before = it.body.clone();
        f(&mut it.body);
        if it.body != before {
            self.dirty_items.insert(it.id.clone());
            if let Some(t) = it.turn_id.clone() {
                self.dirty_turns.insert(t);
            }
        }
        true
    }

    /// Changes a tool call item in place.
    /// A call that ends here also ends the background command it stood for
    /// (a task it launched that the records end with the call itself).
    pub fn tool(&mut self, id: &(impl Borrow<str> + ?Sized), f: impl FnOnce(&mut ToolCall)) -> bool {
        let mut found = false;
        let mut ended: Option<(ToolState, Option<String>)> = None;
        self.update(id, |b| {
            if let ItemBody::ToolCall(t) = b {
                found = true;
                let was_final = t.state.is_final();
                f(t);
                if !was_final && t.state.is_final() {
                    ended = Some((t.state.clone(), t.ended_at.clone()));
                }
            }
        });
        if let Some((st, at)) = ended {
            let key = id.borrow().to_owned();
            self.set_facts(|f| {
                for t in f.tasks.values_mut() {
                    if t.kind == TaskKind::BackgroundShell && !t.state.is_final() && t.launched_by.as_ref().is_some_and(|l| l.as_str() == key) {
                        t.state = match st {
                            ToolState::Succeeded => TaskState::Completed,
                            ToolState::Failed => TaskState::Failed,
                            ToolState::Interrupted | ToolState::Cancelled => TaskState::Interrupted,
                            _ => TaskState::Stopped,
                        };
                        if t.ended_at.is_none() {
                            t.ended_at = at.clone();
                        }
                    }
                }
            });
        }
        found
    }

    pub fn remove(&mut self, id: &(impl Borrow<str> + ?Sized)) {
        if let Some((pos, it)) = self.items.remove(id.borrow()) {
            self.order.remove(&(pos, it.id.clone()));
            self.dirty_items.remove(id.borrow());
            if let Some(t) = &it.turn_id {
                if let Some(v) = self.turn_items.get_mut(t) {
                    v.retain(|x| x.as_str() != id.borrow());
                }
                self.dirty_turns.insert(t.clone());
            }
            self.removed.push(it.id);
        }
    }

    /// An agent record this reader does not map: label, size and a bounded,
    /// masked preview (none for encrypted content).
    pub fn unsupported(&mut self, rec: &Rec, label: impl Into<String>, encrypted: bool) {
        let preview = (!encrypted).then(|| content::head(&yahui_protocol::agent::fallback_preview(rec.value), PREVIEW_MAX_BYTES).to_owned());
        let id = format!("u{}", rec.offset);
        let pos = rec.pos();
        self.upsert(
            id,
            pos,
            None,
            ItemBody::Unsupported(Unsupported {
                label: label.into(),
                size: Some(rec.len as u64),
                preview,
                encrypted: encrypted.then_some(true),
            }),
        );
    }

    // -----------------------------------------------------------------
    // Bodies

    /// A body from the value at `pointer` of the record; `None` when absent
    /// or empty.
    pub fn body(&mut self, rec: &Rec, pointer: &str, how: Render) -> Option<Body> {
        let v = content::at(rec.value, pointer);
        if v.is_null() {
            return None;
        }
        let bytes = content::render(v, how);
        if bytes.is_empty() {
            return None;
        }
        let text = String::from_utf8_lossy(&bytes);
        Some(self.body_text(rec, pointer, how, &text, None))
    }

    /// A body for text already rendered from `pointer` with `how`.
    pub fn body_text(&mut self, rec: &Rec, pointer: &str, how: Render, text: &str, mime: Option<&str>) -> Body {
        if text.len() as u64 <= yahui_protocol::agent::INLINE_MAX_BYTES {
            return Body::inline(text);
        }
        let id = self.locate(rec, pointer, how, mime.map(str::to_owned));
        body_for(text, id, &self.generation, mime.unwrap_or(how.mime()))
    }

    /// A reference to binary content (images) at `pointer`: base64 that
    /// decodes to at least one byte, else `None` (nothing to read; the
    /// caller keeps its block without content).
    pub fn media(&mut self, rec: &Rec, pointer: &str, mime: Option<&str>) -> Option<yahui_protocol::agent::ContentRef> {
        // Decoded once for the exact size: a content read renders the same
        // bytes ([`Render::Base64`]), so the size stated is the size read.
        let size = content::render(content::at(rec.value, pointer), Render::Base64).len() as u64;
        if size == 0 {
            return None;
        }
        let id = self.locate(rec, pointer, Render::Base64, mime.map(str::to_owned));
        Some(yahui_protocol::agent::ContentRef {
            id,
            version: self.generation.clone(),
            size,
            mime: mime.map(str::to_owned),
        })
    }

    /// A reference to what `pointer` renders to with `how`, however small:
    /// for content read only when it is asked for. `None` when it renders
    /// to nothing.
    pub fn reference(&mut self, rec: &Rec, pointer: &str, how: Render) -> Option<yahui_protocol::agent::ContentRef> {
        let size = content::render(content::at(rec.value, pointer), how).len() as u64;
        if size == 0 {
            return None;
        }
        let id = self.locate(rec, pointer, how, None);
        Some(yahui_protocol::agent::ContentRef {
            id,
            version: self.generation.clone(),
            size,
            mime: Some(how.mime().to_owned()),
        })
    }

    /// An image block for the image data at `pointer` ([`Self::media`]):
    /// without `content` when there is nothing to read; with the `width`
    /// and `height` the image's header states when there is
    /// ([`content::image_size`]: a few bytes decoded, not the image).
    pub fn image(&mut self, rec: &Rec, pointer: &str, mime: Option<&str>) -> MediaBlock {
        let content = self.media(rec, pointer, mime);
        let size = content.as_ref().and_then(|_| content::image_size(content::at(rec.value, pointer)));
        MediaBlock {
            content,
            mime: mime.map(str::to_owned),
            name: None,
            width: size.map(|(w, _)| w),
            height: size.map(|(_, h)| h),
            path: None,
            size: None,
            attachment_id: None,
        }
    }

    fn locate(&mut self, rec: &Rec, pointer: &str, how: Render, mime: Option<String>) -> ContentId {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for b in pointer.bytes() {
            h ^= b as u64;
            h = h.wrapping_mul(0x1000_0000_01b3);
        }
        let id = ContentId::from(format!("c{}-{:x}", rec.offset, h & 0xffff_ffff));
        self.contents.insert(
            id.clone(),
            Locator {
                offset: rec.offset,
                len: rec.len,
                pointer: pointer.to_owned(),
                render: how,
                mime,
            },
        );
        id
    }

    pub fn locator(&self, id: &(impl Borrow<str> + ?Sized)) -> Option<&Locator> {
        self.contents.get(id.borrow())
    }

    // -----------------------------------------------------------------
    // Turns

    pub fn current_turn(&self) -> Option<&Turn> {
        self.current_turn
            .as_ref()
            .and_then(|t| self.turns.get(t))
            .map(|(_, t)| t)
    }

    pub fn current_turn_id(&self) -> Option<&TurnId> {
        self.current_turn.as_ref()
    }

    pub fn turn(&self, id: &(impl Borrow<str> + ?Sized)) -> Option<&Turn> {
        self.turns.get(id.borrow()).map(|(_, t)| t)
    }

    /// Starts a turn. A running turn that has no recorded end is left
    /// `unknown` (the records do not say how it ended).
    pub fn begin_turn(&mut self, id: impl Into<TurnId>, pos: u64, started_at: Option<&str>, origin: TurnOriginKind, item: Option<&str>) {
        let id = id.into();
        if self.turns.contains_key(&id) {
            self.current_turn = Some(id);
            return;
        }
        if let Some(cur) = self.current_turn.clone() {
            self.turn_mut(&cur, |t| {
                if t.state == TurnState::Running {
                    t.state = TurnState::Unknown;
                }
            });
        }
        let turn = Turn {
            id: id.clone(),
            position: position(pos),
            revision: Revision::from(0),
            state: TurnState::Running,
            origin: Some(TurnOrigin {
                kind: origin,
                item_id: item.map(ItemId::from),
                task_id: None,
                label: None,
            }),
            outcome: None,
            end_reason: None,
            error: None,
            started_at: started_at.map(str::to_owned),
            ended_at: None,
            duration_ms: None,
            usage: None,
            summary: None,
        };
        self.turn_order.insert((pos, id.clone()));
        self.turns.insert(id.clone(), (pos, turn));
        self.dirty_turns.insert(id.clone());
        self.current_turn = Some(id);
    }

    /// No turn is current any more (the records go on in another session): a
    /// running one is left `unknown`, and what follows belongs to no turn
    /// until the next one begins.
    pub fn leave_turn(&mut self) {
        if let Some(cur) = self.current_turn.take() {
            self.turn_mut(&cur, |t| {
                if t.state == TurnState::Running {
                    t.state = TurnState::Unknown;
                }
            });
        }
    }

    /// Makes sure work has a turn: when none is open (or the open one has
    /// ended) a turn with an unknown origin starts here.
    pub fn ensure_turn(&mut self, id: impl Into<TurnId>, pos: u64, at: Option<&str>) {
        let open = self
            .current_turn()
            .is_some_and(|t| t.state == TurnState::Running);
        if !open {
            self.begin_turn(id, pos, at, TurnOriginKind::Indeterminate, None);
        }
    }

    pub fn turn_mut(&mut self, id: &(impl Borrow<str> + ?Sized), f: impl FnOnce(&mut Turn)) {
        if let Some((_, t)) = self.turns.get_mut(id.borrow()) {
            let before = t.clone();
            f(t);
            if *t != before {
                self.dirty_turns.insert(t.id.clone());
            }
        }
    }

    /// Changes the current turn, if any.
    pub fn with_turn(&mut self, f: impl FnOnce(&mut Turn)) {
        if let Some(cur) = self.current_turn.clone() {
            self.turn_mut(&cur, f);
        }
    }

    /// Items of a turn, in creation order.
    pub fn turn_item_ids(&self, id: &(impl Borrow<str> + ?Sized)) -> &[ItemId] {
        self.turn_items.get(id.borrow()).map(Vec::as_slice).unwrap_or(&[])
    }

    // -----------------------------------------------------------------
    // Info and facts

    pub fn info(&self) -> &SessionInfo {
        &self.info
    }

    pub fn set_info(&mut self, f: impl FnOnce(&mut SessionInfo)) {
        let before = self.info.clone();
        f(&mut self.info);
        if self.info != before {
            self.info_dirty = true;
        }
    }

    pub fn facts(&self) -> &Facts {
        &self.facts
    }

    pub fn set_facts(&mut self, f: impl FnOnce(&mut Facts)) {
        let before = self.facts.clone();
        f(&mut self.facts);
        if self.facts != before {
            self.facts_dirty = true;
        }
    }

    /// One-shot schedules due by `at_ms` (plus `slack_ms`) have fired.
    pub fn fire_due(&mut self, at_ms: i64, slack_ms: i64) {
        let due = |x: &Schedule| {
            x.recurring != Some(true)
                && x.next_at.as_deref().and_then(crate::agents::unix_ms_from_rfc3339).is_some_and(|n| n <= at_ms + slack_ms)
        };
        if self.facts.schedules.iter().any(due) {
            self.set_facts(|f| f.schedules.retain(|x| !due(x)));
        }
    }

    /// Time passes: a one-shot more than [`SCHEDULE_GRACE_MS`] past its time
    /// with no record of its firing fired (or never will: it fires only while
    /// the session runs); a recurring one past its next time no longer knows
    /// the next (the cron expression is not evaluated).
    pub fn sync_schedules(&mut self) {
        let now = crate::codex::clock::unix_ms();
        self.fire_due(now, -SCHEDULE_GRACE_MS);
        let stale = |x: &Schedule| x.recurring == Some(true) && x.next_at.as_deref().and_then(crate::agents::unix_ms_from_rfc3339).is_some_and(|n| n < now);
        if self.facts.schedules.iter().any(stale) {
            self.set_facts(|f| {
                for x in f.schedules.iter_mut().filter(|x| stale(x)) {
                    x.next_at = None;
                }
            });
        }
    }

    // -----------------------------------------------------------------
    // Draining

    fn summarize(&self, turn: &TurnId) -> TurnSummary {
        let mut s = TurnSummary::default();
        let (mut calls, mut files, mut added, mut removed) = (0u32, 0u32, 0u32, 0u32);
        let mut any_counts = false;
        for id in self.turn_item_ids(turn) {
            let Some((_, it)) = self.items.get(id) else { continue };
            if let ItemBody::ToolCall(t) = &it.body {
                calls += 1;
                if let Some(ToolDisplay::Diff { files: fs }) = &t.display {
                    for f in fs {
                        files += 1;
                        if f.added.is_some() || f.removed.is_some() {
                            any_counts = true;
                        }
                        added += f.added.unwrap_or(0);
                        removed += f.removed.unwrap_or(0);
                    }
                }
            }
        }
        if calls > 0 {
            s.tool_calls = Some(calls);
        }
        if files > 0 {
            s.files_changed = Some(files);
        }
        if any_counts {
            s.added_lines = Some(added);
            s.removed_lines = Some(removed);
        }
        s
    }

    /// Takes the changes since the last drain; `None` when nothing changed.
    pub fn drain(&mut self) -> Option<Changes> {
        if self.dirty_items.is_empty()
            && self.dirty_turns.is_empty()
            && self.removed.is_empty()
            && !self.info_dirty
            && !self.facts_dirty
        {
            return None;
        }
        let base = self.revision;
        self.revision += 1;
        let rev = Revision::from(self.revision);
        let mut out = Changes {
            base_revision: base,
            revision: self.revision,
            ..Default::default()
        };
        for id in std::mem::take(&mut self.dirty_items) {
            if let Some((_, it)) = self.items.get_mut(&id) {
                it.revision = rev.clone();
                out.items.push(it.clone());
            }
        }
        out.items.sort_by(|a, b| a.position.numeric_cmp(&b.position).then_with(|| a.id.cmp(&b.id)));
        for id in std::mem::take(&mut self.dirty_turns) {
            let summary = self.summarize(&id);
            if let Some((_, t)) = self.turns.get_mut(&id) {
                t.summary = (summary != TurnSummary::default()).then_some(summary);
                t.revision = rev.clone();
                out.turns.push(t.clone());
            }
        }
        out.removed_items = std::mem::take(&mut self.removed);
        if std::mem::take(&mut self.info_dirty) {
            out.info = Some(self.info.clone());
        }
        out.facts = std::mem::take(&mut self.facts_dirty);
        Some(out)
    }

    // -----------------------------------------------------------------
    // Pages

    /// Items before position `before` (all when `None`), the last `limit` of
    /// them, with the turns they belong to. Returns `(items, turns,
    /// has_more)`.
    pub fn page(&self, before: Option<u64>, limit: usize) -> (Vec<Item>, Vec<Turn>, bool) {
        let mut items: Vec<Item> = Vec::new();
        let range: Box<dyn DoubleEndedIterator<Item = &(u64, ItemId)>> = match before {
            Some(b) => Box::new(self.order.range(..(b, ItemId::from(""))).map(|x| x)),
            None => Box::new(self.order.iter()),
        };
        let mut has_more = false;
        for (_, id) in range.rev() {
            if items.len() == limit {
                has_more = true;
                break;
            }
            if let Some((_, it)) = self.items.get(id) {
                items.push(it.clone());
            }
        }
        items.reverse();
        let mut wanted: BTreeSet<&TurnId> = items.iter().filter_map(|i| i.turn_id.as_ref()).collect();
        if before.is_none() {
            if let Some(t) = &self.current_turn {
                wanted.insert(t);
            }
        }
        let turns = self
            .turn_order
            .iter()
            .filter(|(_, id)| wanted.contains(id))
            .filter_map(|(_, id)| self.turns.get(id).map(|(_, t)| t.clone()))
            .collect();
        (items, turns, has_more)
    }

    /// The numeric position of an item (cursor building).
    pub fn position_of(&self, id: &(impl Borrow<str> + ?Sized)) -> Option<u64> {
        self.items.get(id.borrow()).map(|(p, _)| *p)
    }

    /// All items in order (tests, dumps).
    pub fn items_in_order(&self) -> Vec<&Item> {
        self.order
            .iter()
            .filter_map(|(_, id)| self.items.get(id).map(|(_, i)| i))
            .collect()
    }

    pub fn turns_in_order(&self) -> Vec<&Turn> {
        self.turn_order
            .iter()
            .filter_map(|(_, id)| self.turns.get(id).map(|(_, t)| t))
            .collect()
    }

    /// Rough memory held by the projection (items as JSON), for bounds.
    pub fn approx_bytes(&self) -> usize {
        self.items
            .values()
            .map(|(_, i)| serde_json::to_vec(i).map(|v| v.len()).unwrap_or(0))
            .sum()
    }
}
