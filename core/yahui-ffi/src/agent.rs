//! Agent conversations for Swift: a terminal's chat binding, a watched
//! conversation (state, events, earlier pages, content reads), and sending
//! to its agent (prompt, stop) with the outbox of what was sent.
//!
//! The chat pane renders in a web view, so items cross as JSON (one string
//! per item, the protocol's own shape, 03.03 §3) next to the typed envelope
//! fields Swift needs for lists and diffing (id, kind, position, revision,
//! turn).

use crate::client::{Stop, YahuiClient};
use crate::error::FfiError;
use crate::rt::Rt;
use std::sync::Arc;
use tokio::sync::broadcast;
use yahui_client::{AgentError, AgentWatch, AgentWatchEvent, ItemsQuery, SendError, Sent, SubmitError, WatchOptions};
use yahui_protocol::agent::{AgentIntent, ChatBinding, ContentRef, ConversationState, OutboxEntry, Receipt, TimelineView};
use yahui_client::trace::{scope, sync_scope};
use yahui_protocol::{CommandId, ConversationId, MachineId, Revision, TraceId};

/// `Terminal.chat_binding`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum ChatBindingRecord {
    Bound {
        revision: String,
        token: String,
        conversation_id: String,
        agent_kind: String,
        agent_name: Option<String>,
        /// `launch_session` (the only mode now) or `follow`.
        follow: String,
        observed_at: Option<String>,
        /// The agent's own session id (Copy Session ID); never parsed.
        session_id: Option<String>,
    },
    Unavailable {
        revision: String,
        /// `no_agent`, `resolving` (no agent); `agent_unsupported`;
        /// `awaiting_first_prompt`, `identity_ambiguous`, `identity_unproven`,
        /// … (an agent whose session is not proved). Open vocabulary.
        reason: String,
        /// What the user can do so the session can be proved.
        remedies: Vec<BindingRemedyRecord>,
    },
}

/// `BindingRemedy`: `kind` (`first_prompt`, `install_integration`,
/// `restart_agent`, …) and a command for the user to run themselves.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct BindingRemedyRecord {
    pub kind: String,
    pub command: Option<String>,
}

impl From<&ChatBinding> for ChatBindingRecord {
    fn from(b: &ChatBinding) -> Self {
        match b {
            ChatBinding::Bound { revision, token, conversation_id, agent, follow, observed_at, session_id } => ChatBindingRecord::Bound {
                revision: revision.to_string(),
                token: token.to_string(),
                conversation_id: conversation_id.to_string(),
                agent_kind: agent.kind.clone(),
                agent_name: agent.name.clone(),
                follow: follow.as_str().to_owned(),
                observed_at: observed_at.clone(),
                session_id: session_id.clone(),
            },
            ChatBinding::Unavailable { revision, reason, remedies } => ChatBindingRecord::Unavailable {
                revision: revision.to_string(),
                reason: reason.clone(),
                remedies: remedies.iter().map(|r| BindingRemedyRecord { kind: r.kind.clone(), command: r.command.clone() }).collect(),
            },
        }
    }
}

/// One timeline item: envelope fields plus the whole item as JSON.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ConversationItem {
    pub id: String,
    pub kind: String,
    /// Decimal ordering key (compare numerically).
    pub position: String,
    pub revision: String,
    pub turn_id: Option<String>,
    pub created_at: Option<String>,
    pub json: String,
}

/// A conversation as the client keeps it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ConversationRecord {
    pub conversation_id: String,
    pub machine_id: String,
    pub agent_kind: String,
    pub agent_name: Option<String>,
    pub generation: String,
    pub revision: String,
    pub terminal_id: Option<String>,
    pub parent_conversation_id: Option<String>,
    pub title: Option<String>,
    /// `live.activity.state` while a process is bound; `None`: not bound.
    pub activity: Option<String>,
    /// Earlier items exist that are not loaded (`load_earlier`).
    pub has_more: bool,
    /// In timeline order.
    pub items: Vec<ConversationItem>,
    /// `turns` as a JSON array, in order.
    pub turns_json: String,
    /// `info` (session information) as JSON.
    pub info_json: String,
    /// `live` as JSON; `None`: no process bound.
    pub live_json: Option<String>,
    pub capabilities_json: String,
}

fn record(s: &ConversationState) -> ConversationRecord {
    let c = s.conversation();
    let j = |v: &dyn erased::Ser| v.json();
    ConversationRecord {
        conversation_id: c.id.to_string(),
        machine_id: c.machine_id.to_string(),
        agent_kind: c.agent.kind.clone(),
        agent_name: c.agent.name.clone(),
        generation: c.generation.clone(),
        revision: s.revision().to_string(),
        terminal_id: c.terminal_id.as_ref().map(|t| t.to_string()),
        parent_conversation_id: c.parent.as_ref().map(|p| p.conversation_id.to_string()),
        title: s.info().title.clone(),
        activity: s.live().map(|l| l.activity.state.as_str().to_owned()),
        has_more: s.page().has_more,
        items: s.items().into_iter().map(item_record).collect(),
        turns_json: j(&s.turns()),
        info_json: j(s.info()),
        live_json: s.live().map(|l| j(l)),
        capabilities_json: j(s.capabilities()),
    }
}

/// Everything of a conversation but its items, for a reader that keeps its
/// own copy of the items and fetches only the changed ones (`item_stamps`,
/// `items`): long conversations hold tens of thousands of items.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ConversationHeader {
    pub conversation_id: String,
    pub machine_id: String,
    pub agent_kind: String,
    pub agent_name: Option<String>,
    pub generation: String,
    pub revision: String,
    pub terminal_id: Option<String>,
    pub parent_conversation_id: Option<String>,
    pub title: Option<String>,
    /// `live.activity.state` while a process is bound; `None`: not bound.
    pub activity: Option<String>,
    /// Earlier items exist that are not loaded (`load_earlier`).
    pub has_more: bool,
    /// `page.index_state`: `ready`, `partial`, `building`.
    pub index_state: String,
    pub item_count: u64,
    /// The conversation header (`Conversation`) as JSON.
    pub conversation_json: String,
    /// `turns` as a JSON array, in order.
    pub turns_json: String,
    pub info_json: String,
    /// `None`: no process bound.
    pub live_json: Option<String>,
    pub capabilities_json: String,
    /// The state is the one this device kept from an earlier run, held as
    /// unreachable until this run's first snapshot replaces it (a `Snapshot`
    /// event): drawn as last seen, nothing acts on it.
    pub kept: bool,
}

/// What a reader compares to know whether it holds an item as it is now:
/// its identity, revision and form. Equal stamps: the same item.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ItemStamp {
    pub id: String,
    pub revision: String,
    /// Held as its head (`"head": true`, its bodies left out, 03.03 §8.1).
    /// The whole item read later replaces its head at the same revision
    /// (§8.3), so the revision alone does not tell the two apart.
    pub head: bool,
}

impl ItemStamp {
    pub(crate) fn of(it: &yahui_protocol::agent::Item) -> Self {
        ItemStamp { id: it.id.to_string(), revision: it.revision.to_string(), head: it.head }
    }
}

/// The items changed since a reader's last call (`item_changes`).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ItemChanges {
    /// Pass it as `since` next time.
    pub token: u64,
    /// `stamps` holds every item (the first call, or a new snapshot since
    /// `since`): items a reader holds that are not among them are gone.
    /// Otherwise `stamps` holds the items changed since `since` and
    /// `removed` those of them that are gone.
    pub full: bool,
    pub stamps: Vec<ItemStamp>,
    pub removed: Vec<String>,
}

pub(crate) fn item_changes(c: yahui_client::WatchChanges<'_>, s: &ConversationState) -> ItemChanges {
    let token = c.token;
    match c.items {
        None => ItemChanges { token, full: true, stamps: s.item_values().map(ItemStamp::of).collect(), removed: Vec::new() },
        Some(ids) => {
            let (mut stamps, mut removed) = (Vec::new(), Vec::new());
            for id in ids {
                match s.item(id.as_str()) {
                    Some(it) => stamps.push(ItemStamp::of(it)),
                    None => removed.push(id.to_string()),
                }
            }
            ItemChanges { token, full: false, stamps, removed }
        }
    }
}

/// Part of a referenced body (`read_content_range`).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ContentChunk {
    pub offset: u64,
    pub data: Vec<u8>,
    pub next_offset: u64,
    pub eof: bool,
    /// The whole body's size.
    pub size: u64,
}

/// The header without the turns cache: what [`TurnsCache::header`] must
/// equal (the perf tests compare them).
#[cfg(test)]
pub(crate) fn header(s: &ConversationState) -> ConversationHeader {
    header_with(s, serde_json::to_string(&s.turns()).unwrap_or_default())
}

/// The turns' JSON kept while the item log's turns version stays the same
/// (a long conversation has thousands of turns; most events change none).
#[derive(Default)]
pub(crate) struct TurnsCache(std::sync::Mutex<Option<(u64, String)>>);

impl TurnsCache {
    pub(crate) fn header(&self, version: u64, s: &ConversationState) -> ConversationHeader {
        let mut c = self.0.lock().unwrap();
        let turns = match c.as_ref() {
            Some((v, j)) if *v == version => j.clone(),
            _ => {
                let j = serde_json::to_string(&s.turns()).unwrap_or_default();
                *c = Some((version, j.clone()));
                j
            }
        };
        header_with(s, turns)
    }
}

fn header_with(s: &ConversationState, turns_json: String) -> ConversationHeader {
    let c = s.conversation();
    let j = |v: &dyn erased::Ser| v.json();
    ConversationHeader {
        conversation_id: c.id.to_string(),
        machine_id: c.machine_id.to_string(),
        agent_kind: c.agent.kind.clone(),
        agent_name: c.agent.name.clone(),
        generation: c.generation.clone(),
        revision: s.revision().to_string(),
        terminal_id: c.terminal_id.as_ref().map(|t| t.to_string()),
        parent_conversation_id: c.parent.as_ref().map(|p| p.conversation_id.to_string()),
        title: s.info().title.clone(),
        activity: s.live().map(|l| l.activity.state.as_str().to_owned()),
        has_more: s.page().has_more,
        index_state: serde_json::to_value(s.page().index_state)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_default(),
        item_count: s.item_count() as u64,
        conversation_json: j(c),
        turns_json,
        info_json: j(s.info()),
        live_json: s.live().map(|l| j(l)),
        capabilities_json: j(s.capabilities()),
        kept: false,
    }
}

pub(crate) fn item_record(it: &yahui_protocol::agent::Item) -> ConversationItem {
    ConversationItem {
        id: it.id.to_string(),
        kind: it.kind().to_owned(),
        position: it.position.to_string(),
        revision: it.revision.to_string(),
        turn_id: it.turn_id.as_ref().map(|t| t.to_string()),
        created_at: it.created_at.clone(),
        json: serde_json::to_string(it).unwrap_or_default(),
    }
}

mod erased {
    pub trait Ser {
        fn json(&self) -> String;
    }
    impl<T: serde::Serialize> Ser for T {
        fn json(&self) -> String {
            serde_json::to_string(self).unwrap_or_default()
        }
    }
}

/// What a watch carries (`agent.watch` `view`, 03.03 §8.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ConversationView {
    /// Every item whole.
    Full,
    /// What is drawn without opening anything: each run of work as one
    /// `work` item, the members a closed fold draws beside it (work items
    /// with `"head": true` in their JSON lack their bodies); the rest with
    /// `load_items`.
    Surface,
}

impl From<ConversationView> for TimelineView {
    fn from(v: ConversationView) -> Self {
        match v {
            ConversationView::Full => TimelineView::Full,
            ConversationView::Surface => TimelineView::Surface,
        }
    }
}

/// `load_items`' query: exactly one of `ids` and `runs`; `since` a decimal
/// revision.
fn items_query(ids: Vec<String>, runs: Vec<String>, since: Option<String>) -> Result<(ItemsQuery, Option<Revision>), FfiError> {
    let query = match (ids.is_empty(), runs.is_empty()) {
        (false, true) => ItemsQuery::Ids(ids.into_iter().map(Into::into).collect()),
        (true, false) => ItemsQuery::Runs(runs.into_iter().map(Into::into).collect()),
        _ => return Err(FfiError::InvalidInput { message: "give exactly one of ids and runs".into() }),
    };
    let since = since
        .map(Revision::parse)
        .transpose()
        .map_err(|e| FfiError::InvalidInput { message: format!("since: {e}") })?;
    Ok((query, since))
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum ConversationEvent {
    /// A (new) snapshot replaced the state: read `state()` again.
    Snapshot { revision: String },
    Patched { revision: String },
    /// Being rebuilt (watching again); a `Snapshot` follows.
    Resync { reason: String },
    /// The watch ended for good. `evicted`: the source ended a preload to
    /// make room for another watch; `resource_limit`: a preload found no
    /// reader free. Neither is watched again by itself.
    Closed { reason: String },
    /// Events were missed: read `state()`.
    Lagged { missed: u64 },
    /// The outbox changed: read `outbox()`.
    Outbox,
}

/// A watched conversation. `close()` (or releasing it) ends the watch.
#[derive(uniffi::Object)]
pub struct ConversationWatch {
    rt: Arc<Rt>,
    watch: std::sync::Mutex<Option<Arc<AgentWatch>>>,
    rx: tokio::sync::Mutex<broadcast::Receiver<AgentWatchEvent>>,
    own: Stop,
    client_stop: Arc<Stop>,
    turns: TurnsCache,
}

impl ConversationWatch {
    pub(crate) fn rt(&self) -> &Arc<Rt> {
        &self.rt
    }

    pub(crate) fn agent_watch(&self) -> Option<Arc<AgentWatch>> {
        self.watch.lock().unwrap().clone()
    }
}

impl Drop for ConversationWatch {
    fn drop(&mut self) {
        let _g = self.rt.handle().enter();
        self.watch.lock().unwrap().take();
    }
}

impl YahuiClient {
    pub(crate) fn conversation_watch(&self, machine: MachineId, conversation: ConversationId, opts: WatchOptions) -> Arc<ConversationWatch> {
        let _g = self.rt().handle().enter();
        let w = self.inner_client().watch_agent_with(&machine, &conversation, opts);
        let rx = w.subscribe();
        Arc::new(ConversationWatch {
            rt: self.rt().clone(),
            watch: std::sync::Mutex::new(Some(Arc::new(w))),
            rx: tokio::sync::Mutex::new(rx),
            own: Stop::default(),
            client_stop: self.stop_latch(),
            turns: TurnsCache::default(),
        })
    }
}

#[uniffi::export]
impl YahuiClient {
    /// Watches a conversation (from a terminal's `chat_binding`, or a
    /// sub-agent's `child_conversation`). The state arrives with the first
    /// `Snapshot` event and is kept current until `close()`. `limit`: view
    /// entries in the snapshot. `view` (`None`: full): what the snapshot,
    /// its patches and `load_earlier` pages carry. `preload`: a pane not
    /// shown yet (03.03 §8.2); such a watch may end for good with `Closed`
    /// `evicted` or `resource_limit`. `trace`: the latency trace
    /// (`pane.open`) its watch requests are part of while it is open.
    #[uniffi::method(default(view = None, preload = false, trace = None))]
    pub fn watch_conversation(
        &self,
        machine_id: String,
        conversation_id: String,
        limit: Option<u32>,
        view: Option<ConversationView>,
        preload: bool,
        trace: Option<String>,
    ) -> Result<Arc<ConversationWatch>, FfiError> {
        let m = MachineId::from(machine_id.as_str());
        if self.inner_client().machine(&m).is_none() {
            return Err(FfiError::NotFound { message: format!("machine {machine_id}") });
        }
        let opts = WatchOptions { limit, view: view.map_or(TimelineView::Full, Into::into), preload };
        Ok(sync_scope(trace.map(TraceId::from), || self.conversation_watch(m, ConversationId::from(conversation_id), opts)))
    }

    /// What the user sees now, for the order in which conversation watches
    /// ask for their snapshots (03.03 §8.2): `focused`, the conversation of
    /// the pane with focus (nil: no chat pane has it); `visible`, the other
    /// conversations drawn on screen in any window (empty: none; the
    /// focused one may be among them). Every time a machine's watches ask
    /// (the first load, after the connection comes back, after the route
    /// moves) they ask in this order: the focused conversation's, the
    /// visible ones', then the rest in the order they were first watched. A
    /// class waits for each request of a higher class until that attempt
    /// has its snapshot or failed, at most 3 s. Call it whenever focus or
    /// what is on screen changes; the last call holds, also for watches
    /// opened later, and the same values again change nothing. Never
    /// called: the order of the first watches.
    pub fn set_visible_conversations(&self, focused: Option<ConversationRef>, visible: Vec<ConversationRef>) {
        self.inner_client()
            .set_visible_conversations(focused.map(ConversationRef::key), visible.into_iter().map(ConversationRef::key).collect());
    }

    /// Where the user reads a conversation now: `place` in the app's own
    /// form, given back by `reading_place` in this run and after a restart
    /// (kept on this device with the conversation's items around it);
    /// `anchor_item_id` the item it is in (nil: the end).
    pub fn set_reading_place(&self, machine_id: String, conversation_id: String, place: String, anchor_item_id: Option<String>) {
        self.inner_client()
            .set_reading_place(&MachineId::from(machine_id), &conversation_id, place, anchor_item_id.map(Into::into));
    }

    /// The last reading place told for the conversation, in this run or an
    /// earlier one; nil: none.
    pub fn reading_place(&self, machine_id: String, conversation_id: String) -> Option<String> {
        self.inner_client().reading_place(&MachineId::from(machine_id), &conversation_id)
    }
}

/// A conversation on a machine.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Record)]
pub struct ConversationRef {
    pub machine_id: String,
    pub conversation_id: String,
}

impl ConversationRef {
    fn key(self) -> yahui_client::agent::ConversationKey {
        (MachineId::from(self.machine_id), ConversationId::from(self.conversation_id))
    }
}

#[uniffi::export]
impl ConversationWatch {
    /// The state now; `None` before the first snapshot.
    pub fn state(&self) -> Option<ConversationRecord> {
        self.watch.lock().unwrap().as_ref().and_then(|w| w.state()).map(|s| record(&s))
    }

    /// The next event; `None` once closed.
    pub async fn next(self: Arc<Self>) -> Option<ConversationEvent> {
        let rt = self.rt.clone();
        rt.run(async move {
            let mut rx = self.rx.lock().await;
            loop {
                if self.own.is_set() || self.client_stop.is_set() {
                    return None;
                }
                tokio::select! {
                    _ = self.own.wait() => return None,
                    _ = self.client_stop.wait() => return None,
                    r = rx.recv() => return match r {
                        Ok(AgentWatchEvent::Snapshot { revision }) => Some(ConversationEvent::Snapshot { revision }),
                        Ok(AgentWatchEvent::Patched { revision }) => Some(ConversationEvent::Patched { revision }),
                        Ok(AgentWatchEvent::Resync { reason }) => Some(ConversationEvent::Resync { reason }),
                        Ok(AgentWatchEvent::Closed { reason }) => Some(ConversationEvent::Closed { reason }),
                        Ok(AgentWatchEvent::Outbox) => Some(ConversationEvent::Outbox),
                        Err(broadcast::error::RecvError::Lagged(n)) => Some(ConversationEvent::Lagged { missed: n }),
                        Err(broadcast::error::RecvError::Closed) => None,
                    },
                }
            }
        })
        .await
        .ok()
        .flatten()
    }

    /// Everything but the items; `None` before the first snapshot.
    pub fn header(&self) -> Option<ConversationHeader> {
        self.watch
            .lock()
            .unwrap()
            .as_ref()
            .and_then(|w| w.with_changes_kept(None, |c, s, kept| ConversationHeader { kept, ..self.turns.header(c.turns_version, s) }))
    }

    /// Every item's stamp (unordered): a reader compares them with what it
    /// holds and fetches the changed ones with `items`.
    pub fn item_stamps(&self) -> Vec<ItemStamp> {
        self.watch
            .lock()
            .unwrap()
            .as_ref()
            .and_then(|w| w.with_state(|s| s.item_values().map(ItemStamp::of).collect()))
            .unwrap_or_default()
    }

    /// The items changed since `since` (a `token` of an earlier call; `None`
    /// the first time): only those, unless the state was replaced since
    /// (`full`). A reader that keeps its own copy compares these with what
    /// it holds and fetches the changed ones with `items`, without reading
    /// every item's stamp on each change. Before the first snapshot: `full`
    /// and empty.
    pub fn item_changes(&self, since: Option<u64>) -> ItemChanges {
        self.watch
            .lock()
            .unwrap()
            .as_ref()
            .and_then(|w| w.with_changes(since, item_changes))
            .unwrap_or(ItemChanges { token: 0, full: true, stamps: Vec::new(), removed: Vec::new() })
    }

    /// The items with these ids (unknown ids are left out).
    pub fn items(&self, ids: Vec<String>) -> Vec<ConversationItem> {
        self.watch
            .lock()
            .unwrap()
            .as_ref()
            .and_then(|w| w.with_state(|s| ids.iter().filter_map(|id| s.item(id)).map(item_record).collect()))
            .unwrap_or_default()
    }

    /// Reads part of a referenced body: from `offset`, at most `max_bytes`.
    pub async fn read_content_range(
        self: Arc<Self>,
        content_id: String,
        version: String,
        size: u64,
        offset: u64,
        max_bytes: u64,
    ) -> Result<ContentChunk, FfiError> {
        let rt = self.rt.clone();
        rt.run(async move {
            let w = self.watch.lock().unwrap().clone();
            let Some(w) = w else { return Err(FfiError::Internal { message: "the watch is closed".into() }) };
            let c = ContentRef { id: content_id.into(), version, size, mime: None };
            content_chunk(w.read_content_range(&c, offset, max_bytes).await)
        })
        .await?
    }

    /// Loads the page before the earliest loaded item; returns how many
    /// items it added (0: nothing earlier). `trace`: the latency trace
    /// (`history.older`) this is part of.
    #[uniffi::method(default(trace = None))]
    pub async fn load_earlier(self: Arc<Self>, limit: Option<u32>, trace: Option<String>) -> Result<u32, FfiError> {
        let rt = self.rt.clone();
        rt.run(scope(trace.map(TraceId::from), async move {
            let w = self.watch.lock().unwrap().clone();
            let Some(w) = w else { return Ok(0) };
            let r = w.load_earlier(limit).await;
            r.map(|n| n as u32).map_err(|e| FfiError::Internal { message: e.to_string() })
        }))
        .await?
    }

    /// Reads items (`agent.items`) into the state, page after page until
    /// none is left: `ids` (those items) or `runs` (the members of these
    /// `work` items), exactly one; `head`: heads instead of whole items;
    /// `since`: only items whose revision is higher (decimal). Each page is
    /// merged as it arrives (a head never hides the whole item of the same
    /// revision) and its items show in `item_changes`; no event is sent.
    /// Returns how many items the pages carried (0 before the first
    /// snapshot). `trace`: the latency trace this is part of.
    #[uniffi::method(default(head = false, since = None, trace = None))]
    pub async fn load_items(
        self: Arc<Self>,
        ids: Vec<String>,
        runs: Vec<String>,
        head: bool,
        since: Option<String>,
        trace: Option<String>,
    ) -> Result<u32, FfiError> {
        let (query, since) = items_query(ids, runs, since)?;
        let rt = self.rt.clone();
        rt.run(scope(trace.map(TraceId::from), async move {
            let w = self.watch.lock().unwrap().clone();
            let Some(w) = w else { return Ok(0) };
            let r = w.load_items(query, head, since).await;
            r.map(|n| n as u32).map_err(agent_error)
        }))
        .await?
    }

    /// Reads a referenced body whole (`content` of an item's body:
    /// id, version, size).
    pub async fn read_content(self: Arc<Self>, content_id: String, version: String, size: u64) -> Result<Vec<u8>, FfiError> {
        let rt = self.rt.clone();
        rt.run(async move {
            let w = self.watch.lock().unwrap().clone();
            let Some(w) = w else { return Err(FfiError::Internal { message: "the watch is closed".into() }) };
            let c = ContentRef { id: content_id.into(), version, size, mime: None };
            let r = w.read_content(&c).await;
            r.map_err(agent_error)
        })
        .await?
    }

    /// Ends the watch; a pending `next` returns `None`.
    pub fn close(&self) {
        self.own.stop();
        let _g = self.rt.handle().enter();
        self.watch.lock().unwrap().take();
    }
}

// ---------------------------------------------------------------------------
// Sending: prompt, stop, the outbox

/// One entry of the outbox: an intent this client sent that the agent's
/// state does not account for yet (03.03 §9).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct OutboxRecord {
    pub command_id: String,
    /// `prompt.submit` or `agent.interrupt`.
    pub kind: String,
    /// The prompt's text.
    pub text: Option<String>,
    /// `pending`, `delivered`, `refused`, `unknown`.
    pub receipt: String,
    /// Why it was refused (a capability or text reason word).
    pub reason: Option<String>,
    pub message: Option<String>,
    /// An unknown outcome the user already resolved.
    pub resolved: bool,
    /// An unknown outcome whose text was typed into the agent's input box
    /// and not submitted (`error.details.typed`): it waits there.
    pub typed: bool,
    /// A delivered prompt the agent holds now: `queued` (until its turn
    /// ends) or `steer` (at the turn's next opening, after `steer()`).
    pub queue: Option<String>,
    /// A delivered prompt the agent neither holds nor shows after it
    /// worked and waits again (may be dismissed).
    pub unseen: bool,
    /// The client stopped following the send before its record was final
    /// (`source_lost`, `limit_passed`, `machine_removed`,
    /// `client_stopped`): "Couldn't confirm delivery", with `retry` and
    /// `dismiss` (03.03 §9). `None` otherwise.
    pub unconfirmed: Option<String>,
    /// A refused message that may be sent anyway (`error.details.overridable`;
    /// `send_anyway`, 03.03 §9).
    pub overridable: bool,
    /// A refusal for a screen the reader did not recognise: what it looked
    /// like and the agent's version (`error.details.diagnosis`).
    pub diagnosis: Option<ScreenDiagnosisRecord>,
}

/// What a screen the agent's reader did not recognise looked like, without
/// its text, and the agent's version (`ScreenDiagnosis`, 03.03 §9 "Send
/// anyway"): shown in the refusal's details, never parsed.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ScreenDiagnosisRecord {
    pub screen_shape: String,
    pub agent_version: Option<String>,
}

impl From<&yahui_protocol::agent::ScreenDiagnosis> for ScreenDiagnosisRecord {
    fn from(d: &yahui_protocol::agent::ScreenDiagnosis) -> Self {
        ScreenDiagnosisRecord { screen_shape: d.screen_shape.clone(), agent_version: d.agent_version.clone() }
    }
}

/// A refusal's word, message, whether it may be sent anyway and its diagnosis.
type Refusal = (Option<String>, Option<String>, bool, Option<ScreenDiagnosisRecord>);

fn refusal(r: &Receipt) -> Refusal {
    match r {
        Receipt::Refused { reason, message, overridable, diagnosis } => {
            (Some(reason.clone()), Some(message.clone()), *overridable, diagnosis.as_ref().map(Into::into))
        }
        _ => (None, None, false, None),
    }
}

fn outbox_record(e: &OutboxEntry) -> OutboxRecord {
    let receipt = e.receipt();
    let (reason, message, overridable, diagnosis) = refusal(&receipt);
    let (resolved, typed) = match &receipt {
        Receipt::Unknown { resolved, typed } => (*resolved, *typed),
        _ => (false, false),
    };
    OutboxRecord {
        command_id: e.command_id.to_string(),
        kind: e.intent.kind().to_owned(),
        text: match &e.intent {
            AgentIntent::Prompt(p) => Some(p.text.clone()),
            _ => None,
        },
        receipt: receipt.word().to_owned(),
        reason,
        message,
        resolved,
        typed,
        queue: e.queue.as_ref().map(|d| d.as_str().to_owned()),
        unseen: e.unseen,
        unconfirmed: e.unconfirmed.clone(),
        overridable,
        diagnosis,
    }
}

/// A submitted intent and its receipt when the submission returned.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SentRecord {
    pub command_id: String,
    /// `pending`, `delivered`, `refused`, `unknown`.
    pub receipt: String,
    pub reason: Option<String>,
    pub message: Option<String>,
    /// The command's result as JSON when the record is final and has one
    /// (`AnswerResult`, `SettingResult`).
    pub result_json: Option<String>,
    /// Refused, and it may be sent anyway (`error.details.overridable`).
    pub overridable: bool,
    /// Refused for a screen not recognised: its shape and the agent's version.
    pub diagnosis: Option<ScreenDiagnosisRecord>,
}

fn sent_record(s: Sent) -> SentRecord {
    let (reason, message, overridable, diagnosis) = refusal(&s.receipt);
    SentRecord {
        command_id: s.command_id.to_string(),
        receipt: s.receipt.word().to_owned(),
        reason,
        message,
        result_json: s.command.as_ref().and_then(|c| c.result.as_ref()).map(|r| r.to_string()),
        overridable,
        diagnosis,
    }
}

/// One question's answer when a request takes every question together
/// (`Request.answer_by: questions`): the question's id, the ids of the
/// options chosen (one; several only where the question is `multi_select`)
/// and the text typed (where the question `allows_text`).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct QuestionAnswerRecord {
    pub question_id: String,
    pub option_ids: Vec<String>,
    pub text: Option<String>,
}

fn answer_items(answers: Vec<QuestionAnswerRecord>) -> Vec<yahui_protocol::agent::AnswerItem> {
    answers
        .into_iter()
        .map(|a| yahui_protocol::agent::AnswerItem {
            question_id: a.question_id.into(),
            option_ids: a.option_ids.into_iter().map(Into::into).collect(),
            text: a.text,
        })
        .collect()
}

/// One message `edit_queued` took back, for the composer.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TakenBackRecord {
    pub text: String,
    /// This client's prompt: its attachments as sent (for the composer's
    /// chips), in order.
    pub attachment_ids: Vec<String>,
    /// The outbox entry it was (now gone), if it was this client's prompt.
    pub command_id: Option<String>,
}

/// `edit_queued`'s receipt and what came back (empty unless delivered).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EditQueuedRecord {
    pub sent: SentRecord,
    pub taken: Vec<TakenBackRecord>,
}

fn send_error(e: SendError) -> FfiError {
    match e {
        SendError::NotLoaded => FfiError::NotFound { message: "the conversation is not loaded yet".into() },
        SendError::NotBound => FfiError::Refused {
            code: "binding_unavailable".into(),
            message: "no agent process is bound to this conversation".into(),
            retry: None,
        },
        SendError::Cannot { code, message } => FfiError::Refused { code: code.into(), message, retry: None },
        SendError::Submit(SubmitError::Refused(c)) => c.into(),
        SendError::Submit(SubmitError::NoRoute(m)) => FfiError::NoRoute { machine_id: m.to_string() },
        SendError::Submit(SubmitError::NotDelivered(id)) => FfiError::Refused {
            code: "not_delivered".into(),
            message: format!("command {id} never reached the source"),
            retry: None,
        },
        SendError::Submit(e) => FfiError::Internal { message: e.to_string() },
    }
}

/// A content read's answer: the chunk, or the error with its code kept (a
/// stale or missing reference is `Refused { code: content_stale | not_found }`,
/// which the app shows as an image whose bytes are gone).
fn content_chunk(r: Result<yahui_client::ContentRange, AgentError>) -> Result<ContentChunk, FfiError> {
    r.map(|r| ContentChunk { offset: r.offset, data: r.data, next_offset: r.next_offset, eof: r.eof, size: r.size })
        .map_err(agent_error)
}

/// A watch call's error with its business code kept (`Refused { code }`:
/// `content_stale`, `not_found`, …), as the files calls map theirs.
fn agent_error(e: AgentError) -> FfiError {
    match e {
        AgentError::Call(c) => c.into(),
        AgentError::NoRoute(m) => FfiError::NoRoute { machine_id: m.to_string() },
        e => FfiError::Internal { message: e.to_string() },
    }
}

const SEND_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);
/// A setting change waits for the agent to show it (up to 4 s at the
/// source) before its record is final.
const SETTING_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);
/// A session check waits for the agent's panel (up to 3 s at the source),
/// reads its tab and closes it before its record is final.
const VERIFY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);

#[uniffi::export]
impl ConversationWatch {
    /// What this client sent and still has to account for, in order.
    pub fn outbox(&self) -> Vec<OutboxRecord> {
        self.watch.lock().unwrap().as_ref().map(|w| w.outbox().iter().map(outbox_record).collect()).unwrap_or_default()
    }

    /// Sends a prompt to the conversation's bound agent (control devices).
    /// The receipt says delivered / refused (reason) / unknown / pending;
    /// the agent taking it shows as its user message, and the entry then
    /// leaves the outbox (`Outbox` event). `force`: "Send anyway" (03.03
    /// §9), the source skips its screen and state gates. `trace`: the
    /// latency trace (`message.send`) this is part of.
    #[uniffi::method(default(force = false, trace = None))]
    pub async fn send_prompt(self: Arc<Self>, text: String, force: bool, trace: Option<String>) -> Result<SentRecord, FfiError> {
        let rt = self.rt.clone();
        rt.run(scope(trace.map(TraceId::from), async move {
            let w = self.watch.lock().unwrap().clone();
            let Some(w) = w else { return Err(FfiError::Internal { message: "the watch is closed".into() }) };
            w.send_prompt_with(&text, vec![], force, SEND_TIMEOUT).await.map(sent_record).map_err(send_error)
        }))
        .await?
    }

    /// Sends a prompt with attachments (`attachment_id`s of finished
    /// `AttachmentHandle`s, in order; `text` may be empty). The source
    /// writes their paths into the text in the agent's own syntax; the
    /// user message then shows the text and the attachment blocks.
    /// `force`: "Send anyway" (03.03 §9). `trace`: the latency trace
    /// (`message.send`) this is part of.
    #[uniffi::method(default(force = false, trace = None))]
    pub async fn send_prompt_with_attachments(self: Arc<Self>, text: String, attachment_ids: Vec<String>, force: bool, trace: Option<String>) -> Result<SentRecord, FfiError> {
        let rt = self.rt.clone();
        rt.run(scope(trace.map(TraceId::from), async move {
            let w = self.watch.lock().unwrap().clone();
            let Some(w) = w else { return Err(FfiError::Internal { message: "the watch is closed".into() }) };
            let ids = attachment_ids.into_iter().map(Into::into).collect();
            w.send_prompt_with(&text, ids, force, SEND_TIMEOUT).await.map(sent_record).map_err(send_error)
        }))
        .await?
    }

    /// Stops the agent's running turn: its stop key, once. `trace`: the
    /// latency trace (`agent.stop`) this is part of.
    #[uniffi::method(default(trace = None))]
    pub async fn stop(self: Arc<Self>, trace: Option<String>) -> Result<SentRecord, FfiError> {
        let rt = self.rt.clone();
        rt.run(scope(trace.map(TraceId::from), async move {
            let w = self.watch.lock().unwrap().clone();
            let Some(w) = w else { return Err(FfiError::Internal { message: "the watch is closed".into() }) };
            w.stop(SEND_TIMEOUT).await.map(sent_record).map_err(send_error)
        }))
        .await?
    }

    /// Sends the messages the agent holds at its turn's next opening
    /// (`agent.steer`: agy's alt+m), when the capability is available.
    pub async fn steer(self: Arc<Self>) -> Result<SentRecord, FfiError> {
        let rt = self.rt.clone();
        rt.run(async move {
            let w = self.watch.lock().unwrap().clone();
            let Some(w) = w else { return Err(FfiError::Internal { message: "the watch is closed".into() }) };
            w.steer(SEND_TIMEOUT).await.map(sent_record).map_err(send_error)
        })
        .await?
    }

    /// Takes a held message back to edit it (`agent.edit_queued`, when the
    /// capability is available): the agent's own gesture, then its input
    /// box emptied. `text`: the held message (an outbox entry's text, or a
    /// `live.queue` row's). Delivered: what came back, in the agent's
    /// order, for the composer (above any draft there); the agent may give
    /// back more than the one asked for (agy, Claude Code: all held).
    pub async fn edit_queued(self: Arc<Self>, text: String) -> Result<EditQueuedRecord, FfiError> {
        let rt = self.rt.clone();
        rt.run(async move {
            let w = self.watch.lock().unwrap().clone();
            let Some(w) = w else { return Err(FfiError::Internal { message: "the watch is closed".into() }) };
            let (sent, taken) = w.edit_queued(&text, SEND_TIMEOUT).await.map_err(send_error)?;
            Ok(EditQueuedRecord {
                sent: sent_record(sent),
                taken: taken
                    .into_iter()
                    .map(|t| TakenBackRecord {
                        text: t.text,
                        attachment_ids: t.attachments.iter().map(|a| a.to_string()).collect(),
                        command_id: t.command_id.map(|c| c.to_string()),
                    })
                    .collect(),
            })
        })
        .await?
    }

    /// Answers a pending request (`live.requests[]`) with one of its options
    /// (control devices). For a terminal agent the source reads the screen,
    /// checks the dialog is this request, moves the selection with the arrow
    /// keys and confirms; the receipt says delivered / refused (reason:
    /// `request_gone`, `request_changed`, `option_gone`,
    /// `answer_in_terminal`, …) / unknown. The request leaving the live state
    /// is the effect. `text`: what was typed for an option that `takes_text`.
    /// `answers`: empty for a request answered by one option; for one that
    /// takes every question together (`answer_by: questions`), one entry per
    /// question and `option_id` its submit option. `trace`: the latency
    /// trace (`request.answer`) this is part of.
    #[uniffi::method(default(trace = None))]
    pub async fn answer(
        self: Arc<Self>,
        request_id: String,
        option_id: String,
        text: Option<String>,
        answers: Vec<QuestionAnswerRecord>,
        trace: Option<String>,
    ) -> Result<SentRecord, FfiError> {
        let rt = self.rt.clone();
        rt.run(scope(trace.map(TraceId::from), async move {
            let w = self.watch.lock().unwrap().clone();
            let Some(w) = w else { return Err(FfiError::Internal { message: "the watch is closed".into() }) };
            w.answer(&request_id, &option_id, text, answer_items(answers), SEND_TIMEOUT).await.map(sent_record).map_err(send_error)
        }))
        .await?
    }

    /// Changes the conversation's model or effort (`category`: `model`,
    /// `effort`) to a value `commands()` lists (control devices). The
    /// source types the agent's own session-scoped command and confirms it;
    /// refusals: the capability reasons, `setting_value_unknown`,
    /// `not_supported` (changed in the agent's own picker).
    pub async fn set_setting(self: Arc<Self>, category: String, value: String) -> Result<SentRecord, FfiError> {
        let rt = self.rt.clone();
        rt.run(async move {
            let w = self.watch.lock().unwrap().clone();
            let Some(w) = w else { return Err(FfiError::Internal { message: "the watch is closed".into() }) };
            let c = yahui_protocol::agent::SettingCategory::from(category.as_str());
            w.set_setting(c, &value, SETTING_TIMEOUT).await.map(sent_record).map_err(send_error)
        })
        .await?
    }

    /// Checks which session takes input (`agent.verify_session`, when the
    /// capability is available: the session moved or is unclear). The
    /// source types the agent's own command that names its session and
    /// binds the terminal to it when it is exactly one the process holds.
    /// Delivered: `result_json` is the `VerifySessionResult` (`verified`
    /// with the conversation bound now, or `not_verified` with its reason);
    /// refused: the capability reasons (`draft_present`, `menu_open`, ...).
    pub async fn verify_session(self: Arc<Self>) -> Result<SentRecord, FfiError> {
        let rt = self.rt.clone();
        rt.run(async move {
            let w = self.watch.lock().unwrap().clone();
            let Some(w) = w else { return Err(FfiError::Internal { message: "the watch is closed".into() }) };
            w.verify_session(VERIFY_TIMEOUT).await.map(sent_record).map_err(send_error)
        })
        .await?
    }

    /// `agent.commands` as JSON (`AgentCommandsResult`): the agent's slash
    /// commands with provenance and behaviour, and its model / effort
    /// choices. Read on demand (the composer's `/` menu, a chip).
    pub async fn commands_json(self: Arc<Self>) -> Result<String, FfiError> {
        let rt = self.rt.clone();
        rt.run(async move {
            let w = self.watch.lock().unwrap().clone();
            let Some(w) = w else { return Err(FfiError::Internal { message: "the watch is closed".into() }) };
            let r = w.commands().await.map_err(agent_error)?;
            serde_json::to_string(&r).map_err(|e| FfiError::Internal { message: e.to_string() })
        })
        .await?
    }

    /// `agent.reread` as JSON (`AgentRereadResult`): Retry on the gap item
    /// `item_id`. Recovered: the watch resets and watches again (a `Resync`
    /// event, then the snapshot without the gap); otherwise `reason` says
    /// why and nothing changes.
    pub async fn reread_json(self: Arc<Self>, item_id: String) -> Result<String, FfiError> {
        let rt = self.rt.clone();
        rt.run(async move {
            let w = self.watch.lock().unwrap().clone();
            let Some(w) = w else { return Err(FfiError::Internal { message: "the watch is closed".into() }) };
            let r = w.reread(&item_id.into()).await.map_err(agent_error)?;
            serde_json::to_string(&r).map_err(|e| FfiError::Internal { message: e.to_string() })
        })
        .await?
    }

    /// "Check status": asks the journal again for a sent command.
    pub async fn check(self: Arc<Self>, command_id: String) -> Result<(), FfiError> {
        let rt = self.rt.clone();
        rt.run(async move {
            let w = self.watch.lock().unwrap().clone();
            let Some(w) = w else { return Ok(()) };
            w.check(&CommandId::from(command_id)).await.map(|_| ()).map_err(agent_error)
        })
        .await?
    }

    /// The user dealt with an unknown outcome (looked at the terminal): the
    /// terminal takes input again and the entry leaves. Nothing is resent.
    /// `trace`: the latency trace (Unblock) this is part of.
    #[uniffi::method(default(trace = None))]
    pub async fn resolve(self: Arc<Self>, command_id: String, trace: Option<String>) -> Result<(), FfiError> {
        let rt = self.rt.clone();
        rt.run(scope(trace.map(TraceId::from), async move {
            let w = self.watch.lock().unwrap().clone();
            let Some(w) = w else { return Ok(()) };
            w.resolve(&CommandId::from(command_id)).await.map(|_| ()).map_err(agent_error)
        }))
        .await?
    }

    /// "Retry" on an entry whose delivery could not be confirmed: the same
    /// text and attachments (or stop, steer, setting) as a new command,
    /// which takes the entry's place. Refused `not_unconfirmed` /
    /// `not_supported` (an edit of held messages, an answer).
    pub async fn retry(self: Arc<Self>, command_id: String) -> Result<SentRecord, FfiError> {
        let rt = self.rt.clone();
        rt.run(async move {
            let w = self.watch.lock().unwrap().clone();
            let Some(w) = w else { return Err(FfiError::Internal { message: "the watch is closed".into() }) };
            w.retry(&CommandId::from(command_id), SEND_TIMEOUT).await.map(sent_record).map_err(send_error)
        })
        .await?
    }

    /// "Send anyway" on a refused message whose refusal may be overridden
    /// (`OutboxRecord::overridable`): its text and attachments again as a
    /// new command with `force`, which takes the entry's place (03.03 §9).
    /// Refused `not_overridable` for any other entry.
    pub async fn send_anyway(self: Arc<Self>, command_id: String) -> Result<SentRecord, FfiError> {
        let rt = self.rt.clone();
        rt.run(async move {
            let w = self.watch.lock().unwrap().clone();
            let Some(w) = w else { return Err(FfiError::Internal { message: "the watch is closed".into() }) };
            w.send_anyway(&CommandId::from(command_id), SEND_TIMEOUT).await.map(sent_record).map_err(send_error)
        })
        .await?
    }

    /// Removes a refused entry the user acknowledged ("Not delivered").
    pub fn dismiss(&self, command_id: String) {
        if let Some(w) = self.watch.lock().unwrap().as_ref() {
            w.dismiss(&CommandId::from(command_id));
        }
    }
}

#[cfg(test)]
mod refusal_tests {
    use super::{refusal, ScreenDiagnosisRecord};
    use yahui_protocol::agent::{Receipt, ScreenDiagnosis};

    /// A refused message's receipt crosses with whether it may be sent
    /// anyway and what the screen looked like (03.03 §9 "Send anyway");
    /// any other receipt with neither.
    #[test]
    fn a_refusal_crosses_with_overridable_and_its_diagnosis() {
        let d = ScreenDiagnosis { screen_shape: "rule(─,full) / prompt(›,bold)".into(), agent_version: Some("0.174.0".into()) };
        let r = Receipt::Refused { reason: "screen_unknown".into(), message: "not typed".into(), overridable: true, diagnosis: Some(d) };
        assert_eq!(
            refusal(&r),
            (
                Some("screen_unknown".into()),
                Some("not typed".into()),
                true,
                Some(ScreenDiagnosisRecord { screen_shape: "rule(─,full) / prompt(›,bold)".into(), agent_version: Some("0.174.0".into()) })
            )
        );
        let plain = Receipt::Refused { reason: "session_moved".into(), message: String::new(), overridable: false, diagnosis: None };
        assert_eq!(refusal(&plain).2, false);
        assert_eq!(refusal(&Receipt::Delivered), (None, None, false, None));
    }
}

#[cfg(test)]
mod answer_tests {
    use super::{answer_items, QuestionAnswerRecord};
    use yahui_protocol::agent::AnswerItem;

    /// The page's answers to questions taken together, as the app passes
    /// them: one `AnswerItem` per question, in order, with the text typed
    /// for a question where there is one.
    #[test]
    fn question_answers_become_answer_items() {
        let r = |q: &str, o: &[&str], t: Option<&str>| QuestionAnswerRecord {
            question_id: q.into(),
            option_ids: o.iter().map(|s| s.to_string()).collect(),
            text: t.map(Into::into),
        };
        let items = answer_items(vec![r("q0", &["q0o1"], None), r("q1", &[], Some("typed")), r("q2", &["q2o0"], Some("and this"))]);
        let want = |q: &str, o: &[&str], t: Option<&str>| AnswerItem {
            question_id: q.into(),
            option_ids: o.iter().map(|s| (*s).into()).collect(),
            text: t.map(Into::into),
        };
        assert_eq!(items, vec![want("q0", &["q0o1"], None), want("q1", &[], Some("typed")), want("q2", &["q2o0"], Some("and this"))]);
        assert!(answer_items(Vec::new()).is_empty(), "one question's answer: none");
    }
}

#[cfg(test)]
mod view_tests {
    use super::*;

    /// `load_items` takes exactly one of `ids` and `runs`, and `since` as a
    /// decimal revision; the view crosses as the protocol's.
    #[test]
    fn an_items_query_is_ids_or_runs_and_since_is_decimal() {
        let (q, s) = items_query(vec!["i4".into()], vec![], None).unwrap();
        assert_eq!((q, s), (ItemsQuery::Ids(vec!["i4".to_owned().into()]), None));
        let (q, s) = items_query(vec![], vec!["w:i2".into()], Some("11".into())).unwrap();
        assert_eq!((q, s), (ItemsQuery::Runs(vec!["w:i2".to_owned().into()]), Some(Revision::from(11))));
        for (ids, runs, since) in [(vec![], vec![], None), (vec!["i4".to_owned()], vec!["w:i2".to_owned()], None), (vec!["i4".to_owned()], vec![], Some("x1".to_owned()))] {
            assert!(matches!(items_query(ids, runs, since), Err(FfiError::InvalidInput { .. })));
        }
        assert_eq!(TimelineView::from(ConversationView::Surface), TimelineView::Surface);
        assert_eq!(TimelineView::from(ConversationView::Full), TimelineView::Full);
    }

    /// A side question crosses as any item: its kind, no turn, its fields in the JSON the views read.
    #[test]
    fn a_side_question_crosses_in_no_turn() {
        use yahui_protocol::agent::{Body, Item, ItemBody, SideQuestion, SideQuestionState};
        let it = Item {
            id: "btw:b1".to_owned().into(),
            position: yahui_protocol::Position::from(512),
            revision: Revision::from(1),
            turn_id: None,
            created_at: Some("2026-01-01T00:00:20Z".into()),
            head: false,
            body: ItemBody::SideQuestion(SideQuestion { state: SideQuestionState::Completed, question: Some(Body::inline("Why?")), answer: Some(Body::inline("**Because.**")), asked_at: Some("2026-01-01T00:00:15Z".into()) }),
        };
        let r = item_record(&it);
        assert_eq!((r.kind.as_str(), r.turn_id.as_deref()), ("side_question", None));
        let v: serde_json::Value = serde_json::from_str(&r.json).unwrap();
        assert_eq!(v["question"]["text"], "Why?");
        assert_eq!(v["answer"]["text"], "**Because.**");
        assert_eq!(v["state"], "completed");
        assert_eq!(v["asked_at"], "2026-01-01T00:00:15Z");
    }
}

#[cfg(test)]
mod stamp_tests {
    //! What a reader of `item_changes` compares to decide which items to
    //! fetch again (the app's `ChatSession.refresh`), with the protocol's
    //! hand-written fixture `timeline_views.json`.
    use super::*;
    use std::collections::HashMap;
    use yahui_protocol::agent::AgentItemsResult;

    fn fixture(key: &str) -> serde_json::Value {
        let all: serde_json::Value = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../yahui-protocol/tests/fixtures/agent/timeline_views.json"
        )))
        .unwrap();
        all[key].clone()
    }

    /// The reader `ConversationWatch::item_changes` describes: it keeps the
    /// stamp of each item it holds and fetches with `items` every item whose
    /// stamp is not the one it holds.
    #[derive(Default)]
    struct Reader {
        held: HashMap<String, ItemStamp>,
        token: Option<u64>,
    }

    impl Reader {
        /// The items it fetches now.
        fn pull(&mut self, log: &yahui_client::ItemLog, s: &ConversationState) -> Vec<String> {
            let c = item_changes(log.changes(self.token), s);
            self.token = Some(c.token);
            let mut fetch = Vec::new();
            for stamp in c.stamps {
                if self.held.get(&stamp.id) != Some(&stamp) {
                    fetch.push(stamp.id.clone());
                    self.held.insert(stamp.id.clone(), stamp);
                }
            }
            fetch
        }
    }

    fn head(s: &ConversationState, id: &str) -> bool {
        let j: serde_json::Value = serde_json::from_str(&item_record(s.item(id).unwrap()).json).unwrap();
        j["head"] == serde_json::Value::Bool(true)
    }

    /// The whole item that takes the place of its head at the same revision
    /// (03.03 §8.3) is a change its reader sees, whether it was read on
    /// demand (`agent.items {ids}`) or a new snapshot carries it whole: the
    /// reader fetches it again and holds the whole item, so a row opened
    /// draws its details instead of "Couldn't load the details".
    #[test]
    fn a_whole_item_in_place_of_its_head_is_fetched_again() {
        let surface = fixture("surface_snapshot");
        let mut st = ConversationState::from_snapshot(serde_json::from_value(surface.clone()).unwrap()).unwrap();
        let mut log = yahui_client::ItemLog::default();
        log.reset();
        let mut reader = Reader::default();
        assert!(reader.pull(&log, &st).contains(&"i4".to_owned()));
        assert!(head(&st, "i4"));

        // Read whole at the head's revision, merged and noted as
        // `AgentWatch::load_items` does.
        let whole: AgentItemsResult = serde_json::from_value(fixture("ids_result")).unwrap();
        assert_eq!(whole.items[0].revision, st.item("i4").unwrap().revision);
        st.merge_items(whole).unwrap();
        log.touch(&"i4".to_owned().into());
        assert!(!head(&st, "i4"));
        assert_eq!(reader.pull(&log, &st), ["i4"], "the whole item read is fetched");
        assert!(reader.pull(&log, &st).is_empty(), "and only once");

        // A new snapshot that carries it whole where the reader holds its head.
        let st = ConversationState::from_snapshot(serde_json::from_value(surface.clone()).unwrap()).unwrap();
        let mut log = yahui_client::ItemLog::default();
        log.reset();
        let mut reader = Reader::default();
        reader.pull(&log, &st);
        let mut again = surface;
        let at = again["items"].as_array().unwrap().iter().position(|i| i["id"] == "i4").unwrap();
        again["items"][at] = fixture("ids_result")["items"][0].clone();
        let st = ConversationState::from_snapshot(serde_json::from_value(again).unwrap()).unwrap();
        log.reset();
        assert!(!head(&st, "i4"));
        assert_eq!(reader.pull(&log, &st), ["i4"], "the snapshot's whole item is fetched");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use yahui_client::CallError;
    use yahui_protocol::error::{ApiError, ApiErrorCode, Retry};

    /// A content read refused with a business code (a stale or missing
    /// reference) keeps its code across the FFI, so the app can tell an
    /// image whose bytes are gone from one it could not read now.
    #[test]
    fn a_refused_content_read_keeps_its_code() {
        for code in [ApiErrorCode::ContentStale, ApiErrorCode::from("not_found")] {
            let rpc = ApiError::new(code.clone(), "the body is gone", Retry::Never).into();
            match content_chunk(Err(AgentError::Call(CallError::Rpc(rpc)))) {
                Err(FfiError::Refused { code: c, retry, .. }) => {
                    assert_eq!(c, code.as_str());
                    assert_eq!(retry.as_deref(), Some("never"));
                }
                other => panic!("{code:?}: {other:?}"),
            }
        }
        assert!(matches!(content_chunk(Err(AgentError::Protocol("bad base64".into()))), Err(FfiError::Internal { .. })));
    }
}
