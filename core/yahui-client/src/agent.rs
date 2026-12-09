//! Agent conversations: `agent.watch` over a machine's selected route, the
//! reducer state ([`ConversationState`]) kept current from `agent.patch`,
//! history pages, `agent.items` reads merged into it, chunked content reads.
//!
//! A watch keeps itself current: any reducer error, an `agent.reset`, a
//! closed watch, a sequence gap or a lost connection means "watch again"
//! (03.03 §8); the new snapshot replaces the state and the watcher sees
//! [`AgentWatchEvent::Resync`]. Nothing is replayed or guessed in between.
//! Except: a watch the source ended to make room (`watch.closed` reason
//! `evicted`), and a preload watch the source refused, end for good
//! ([`AgentWatchEvent::Closed`]); the caller decides whether to watch again
//! (03.03 §8.2).

use crate::client::{new_command_id, Client, Event, SubmitError};
use crate::conn::{CallError, Connection};
use base64::Engine as _;
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;
use tokio::sync::{broadcast, mpsc};
use tracing::debug;
use yahui_protocol::agent::{
    AgentEvent, AgentHistoryParams, AgentHistoryResult, AgentIntent, AgentItemsParams, AgentItemsResult, AgentTarget, AgentWatchParams,
    AgentWatchResult, ContentReadResult, TimelineView, AGENT_ITEMS,
    AgentCommandsResult, ContentRef, ConversationState, EditQueued, EditQueuedResult, Interrupt, Outbox, OutboxEntry, PromptSubmit, Receipt, Steer,
    SettingCategory, SettingSet, VerifySession, AGENT_COMMANDS, AGENT_CONTENT_READ, AGENT_HISTORY, AGENT_WATCH, CHUNK_MAX_BYTES,
    AgentRereadResult, AnswerItem, ItemId, RereadOutcome, RereadReason, RequestAnswer, AGENT_REREAD,
};
use yahui_protocol::command::Command;
use yahui_protocol::methods::COMMAND_RESOLVE;
use yahui_protocol::CommandId;
use yahui_protocol::catalog::WatchEvent;
use yahui_protocol::{ConversationId, MachineId, Revision};

/// Agent watch events arrive on the hub connection's notification stream;
/// this routes them to their watch by `(connection, watch_id)`. Events of a
/// watch whose response is still on its way are held briefly (bounded).
#[derive(Default)]
pub(crate) struct AgentRoutes {
    routes: HashMap<(usize, String), mpsc::UnboundedSender<Value>>,
    early: VecDeque<(usize, String, Value)>,
}

impl AgentRoutes {
    const EARLY_MAX: usize = 256;

    /// Takes an event if it belongs to an agent watch (or may: held);
    /// gives it back otherwise.
    pub(crate) fn offer(&mut self, conn: usize, params: Value) -> Option<Value> {
        let Some(wid) = params.get("watch_id").and_then(Value::as_str).map(str::to_owned) else {
            return Some(params);
        };
        let key = (conn, wid);
        if let Some(tx) = self.routes.get(&key) {
            if tx.send(params).is_err() {
                self.routes.remove(&key);
            }
            return None;
        }
        let ty = params.get("type").and_then(Value::as_str).unwrap_or("");
        if ty.starts_with("agent.") || ty.starts_with("files.") || ty.starts_with("git.") {
            if self.early.len() == Self::EARLY_MAX {
                self.early.pop_front();
            }
            self.early.push_back((key.0, key.1, params));
            return None;
        }
        Some(params)
    }

    pub(crate) fn register(&mut self, conn: usize, wid: &str, tx: mpsc::UnboundedSender<Value>) {
        let mut keep = VecDeque::new();
        for (c, w, v) in self.early.drain(..) {
            if c == conn && w == wid {
                let _ = tx.send(v);
            } else {
                keep.push_back((c, w, v));
            }
        }
        self.early = keep;
        self.routes.insert((conn, wid.to_owned()), tx);
    }

    pub(crate) fn unregister(&mut self, conn: usize, wid: &str) {
        self.routes.remove(&(conn, wid.to_owned()));
    }
}

pub(crate) fn conn_key(c: &Arc<Connection>) -> usize {
    Arc::as_ptr(c) as usize
}

/// What happened to a watched conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentWatchEvent {
    /// A (new) snapshot replaced the state.
    Snapshot { revision: String },
    /// A patch was applied.
    Patched { revision: String },
    /// The state is being rebuilt (watching again).
    Resync { reason: String },
    /// The watch ended for good (the conversation is gone, or closed).
    Closed { reason: String },
    /// The outbox changed (a record arrived, an entry was settled or
    /// dismissed).
    Outbox,
}

#[derive(Debug, thiserror::Error)]
pub enum AgentError {
    #[error("no hub reaches machine {0}")]
    NoRoute(MachineId),
    #[error(transparent)]
    Call(#[from] CallError),
    #[error("unexpected answer: {0}")]
    Protocol(String),
    #[error("{0}")]
    State(#[from] yahui_protocol::agent::AgentStateError),
}

/// Which items of a watched conversation changed, in order, so a reader
/// that keeps its own copy asks for the changed ones only instead of
/// comparing every item (a long conversation holds tens of thousands).
/// A snapshot starts it afresh: a token from before it means "everything".
#[derive(Debug, Clone, Default)]
pub struct ItemLog {
    seq: u64,
    floor: u64,
    /// When the turns last changed (a snapshot, a patch or page with turns).
    turns_at: u64,
    at: HashMap<ItemId, u64>,
    order: std::collections::BTreeMap<u64, ItemId>,
}

impl ItemLog {
    /// A new snapshot replaced the state.
    pub fn reset(&mut self) {
        self.seq += 1;
        self.floor = self.seq;
        self.turns_at = self.seq;
        self.at.clear();
        self.order.clear();
    }

    /// The turns changed.
    pub fn turns_touched(&mut self) {
        self.seq += 1;
        self.turns_at = self.seq;
    }

    /// Changes whenever the turns may have: a reader that derives something
    /// from them all (their JSON) keeps it while this stays the same.
    pub fn turns_version(&self) -> u64 {
        self.turns_at
    }

    /// Item `id` changed (upserted, appended to, removed, merged).
    pub fn touch(&mut self, id: &ItemId) {
        self.seq += 1;
        if let Some(old) = self.at.insert(id.clone(), self.seq) {
            self.order.remove(&old);
        }
        self.order.insert(self.seq, id.clone());
    }

    /// What an applied patch touched.
    pub fn patched(&mut self, p: &yahui_protocol::agent::AgentPatch) {
        if !p.turns.is_empty() || !p.removed_turns.is_empty() {
            self.turns_touched();
        }
        for id in &p.removed_items {
            self.touch(id);
        }
        for it in &p.items {
            self.touch(&it.id);
        }
        for a in &p.appends {
            self.touch(&a.item_id);
        }
    }

    /// Where the log stands now.
    pub fn token(&self) -> u64 {
        self.seq
    }

    /// The items changed after `token`, each once, oldest change first;
    /// `None` when the token is from before the last snapshot (or not one
    /// of this log's): everything may have changed.
    pub fn since(&self, token: u64) -> Option<impl Iterator<Item = &ItemId>> {
        (token >= self.floor && token <= self.seq).then(|| self.order.range(token + 1..).map(|(_, id)| id))
    }

    /// What changed after `since` (`None`: a reader that holds nothing).
    pub fn changes(&self, since: Option<u64>) -> WatchChanges<'_> {
        WatchChanges {
            token: self.seq,
            items: since.and_then(|t| self.since(t)).map(|i| i.collect()),
            turns_version: self.turns_at,
        }
    }
}

/// What changed in a watched conversation since a reader's token
/// ([`AgentWatch::with_changes`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchChanges<'a> {
    /// Where the log stands now: the reader's next `since`.
    pub token: u64,
    /// The items changed, each once; `None`: every item may have.
    pub items: Option<Vec<&'a ItemId>>,
    /// [`ItemLog::turns_version`].
    pub turns_version: u64,
}

/// How a watch reads (`agent.watch` `limit`, `view`, `preload`; 03.03
/// §8.1–§8.2). The default: the source's default page, the full view, not
/// a preload.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WatchOptions {
    /// View entries in the snapshot.
    pub limit: Option<u32>,
    /// The snapshot, its patches and its earlier pages carry this view.
    pub view: TimelineView,
    /// Kept ahead of need: the source may end it (`evicted`) and refuses it
    /// (`resource_limit`) rather than release a reader; either ends this
    /// watch for good.
    pub preload: bool,
}

/// Which items [`AgentWatch::load_items`] reads (`agent.items`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ItemsQuery {
    /// These items.
    Ids(Vec<ItemId>),
    /// The members of these `work` items.
    Runs(Vec<ItemId>),
}

struct Current {
    conn: Arc<Connection>,
    watch_id: String,
    cache_epoch: String,
    seq: u64,
}

struct Shared {
    client: Client,
    machine: MachineId,
    conversation: ConversationId,
    opts: WatchOptions,
    state: Mutex<Option<ConversationState>>,
    /// Which items changed since when (lock order: state, then log).
    log: Mutex<ItemLog>,
    /// Yahui's own sends on this conversation (lock order: outbox, then
    /// state).
    outbox: Mutex<Outbox>,
    current: Mutex<Option<Current>>,
    events: broadcast::Sender<AgentWatchEvent>,
    stopped: std::sync::atomic::AtomicBool,
    /// Watch again now (a send ended unconfirmed: the conversation is read
    /// afresh so the record can settle it).
    refresh: tokio::sync::Notify,
}

/// A watched conversation. Dropping it closes the watch.
pub struct AgentWatch {
    shared: Arc<Shared>,
    task: tokio::task::JoinHandle<()>,
    records: tokio::task::JoinHandle<()>,
}

impl Drop for AgentWatch {
    fn drop(&mut self) {
        self.shared.stopped.store(true, std::sync::atomic::Ordering::SeqCst);
        self.task.abort();
        self.records.abort();
        if let Some(c) = self.shared.current.lock().unwrap().take() {
            self.shared.client.agent_routes().lock().unwrap().unregister(conn_key(&c.conn), &c.watch_id);
            let conn = c.conn.clone();
            let wid = c.watch_id.clone();
            if let Ok(h) = tokio::runtime::Handle::try_current() {
                h.spawn(async move {
                    let _ = conn.request("watch.close", json!({"watch_id": wid})).await;
                });
            }
        }
    }
}

impl AgentWatch {
    /// The state now (`None` until the first snapshot arrived).
    pub fn state(&self) -> Option<ConversationState> {
        self.shared.state.lock().unwrap().clone()
    }

    /// Reads the state in place (no copy); `None` until the first snapshot.
    /// Long conversations (tens of thousands of items) are read this way
    /// so a reader takes only what it needs.
    pub fn with_state<R>(&self, f: impl FnOnce(&ConversationState) -> R) -> Option<R> {
        self.shared.state.lock().unwrap().as_ref().map(f)
    }

    /// Reads the state in place with what changed since `since` (a
    /// [`WatchChanges::token`] this watch returned before; `None`: everything).
    pub fn with_changes<R>(&self, since: Option<u64>, f: impl FnOnce(WatchChanges<'_>, &ConversationState) -> R) -> Option<R> {
        let st = self.shared.state.lock().unwrap();
        let s = st.as_ref()?;
        let log = self.shared.log.lock().unwrap();
        Some(f(log.changes(since), s))
    }

    pub fn subscribe(&self) -> broadcast::Receiver<AgentWatchEvent> {
        self.shared.events.subscribe()
    }

    pub fn conversation_id(&self) -> &ConversationId {
        &self.shared.conversation
    }

    /// Loads the page before the earliest loaded item into the state.
    /// Returns the number of items it added (0: nothing earlier).
    pub async fn load_earlier(&self, limit: Option<u32>) -> Result<usize, AgentError> {
        let (gen, before, conn) = {
            let st = self.shared.state.lock().unwrap();
            let Some(s) = st.as_ref() else { return Ok(0) };
            let Some(before) = s.page().before.clone() else { return Ok(0) };
            let cur = self.shared.current.lock().unwrap();
            let Some(c) = cur.as_ref() else { return Ok(0) };
            (s.conversation().generation.clone(), before, c.conn.clone())
        };
        let v = conn.request(AGENT_HISTORY, history_params(&self.shared, gen, before, limit)).await?;
        let page: AgentHistoryResult = serde_json::from_value(v).map_err(|e| AgentError::Protocol(e.to_string()))?;
        let n = page.items.len();
        let ids: Vec<ItemId> = page.items.iter().map(|i| i.id.clone()).collect();
        let turns = !page.turns.is_empty();
        let mut st = self.shared.state.lock().unwrap();
        if let Some(s) = st.as_mut() {
            s.merge_history(page)?;
            let mut log = self.shared.log.lock().unwrap();
            for id in &ids {
                log.touch(id);
            }
            if turns {
                log.turns_touched();
            }
        }
        Ok(n)
    }

    /// Reads items with `agent.items` and merges them into the state
    /// ([`ConversationState::merge_items`]: a head never hides the whole
    /// item of the same revision), page after page until the source says
    /// nothing is left; each page is merged as it arrives, and its items
    /// show in [`AgentWatch::with_changes`]. `head`: heads instead of whole
    /// items; `since`: only items whose revision is higher. Returns how many
    /// items the pages carried (0 also before the first snapshot). A page of
    /// another generation is an error (`State`); the watch resyncs by itself.
    pub async fn load_items(&self, query: ItemsQuery, head: bool, since: Option<Revision>) -> Result<usize, AgentError> {
        let (gen, conn) = {
            let st = self.shared.state.lock().unwrap();
            let Some(s) = st.as_ref() else { return Ok(0) };
            let cur = self.shared.current.lock().unwrap();
            let Some(c) = cur.as_ref() else { return Ok(0) };
            (s.conversation().generation.clone(), c.conn.clone())
        };
        let Some(p) = items_params(&self.shared, gen, query, head, since) else { return Ok(0) };
        follow_items(
            p,
            |p| {
                let conn = conn.clone();
                async move {
                    let v = conn.request(AGENT_ITEMS, serde_json::to_value(&p).expect("encodable")).await?;
                    serde_json::from_value::<AgentItemsResult>(v).map_err(|e| AgentError::Protocol(e.to_string()))
                }
            },
            |r| {
                let mut st = self.shared.state.lock().unwrap();
                let mut log = self.shared.log.lock().unwrap();
                merge_items_into(st.as_mut(), &mut log, r)
            },
        )
        .await
    }

    /// Reads a referenced body whole (32 KiB chunks).
    pub async fn read_content(&self, content: &ContentRef) -> Result<Vec<u8>, AgentError> {
        let conn = self
            .shared
            .current
            .lock()
            .unwrap()
            .as_ref()
            .map(|c| c.conn.clone())
            .ok_or_else(|| AgentError::NoRoute(self.shared.machine.clone()))?;
        read_content(&conn, &self.shared.machine, &self.shared.conversation, content).await
    }

    /// Reads part of a referenced body: from `offset`, at most `max_bytes`
    /// (in 32 KiB chunks). The byte tiers (03.03 §1) read a head, a tail or
    /// the next page without loading the rest.
    pub async fn read_content_range(&self, content: &ContentRef, offset: u64, max_bytes: u64) -> Result<ContentRange, AgentError> {
        let conn = self
            .shared
            .current
            .lock()
            .unwrap()
            .as_ref()
            .map(|c| c.conn.clone())
            .ok_or_else(|| AgentError::NoRoute(self.shared.machine.clone()))?;
        read_content_range(&conn, &self.shared.machine, &self.shared.conversation, content, offset, max_bytes).await
    }
}

/// Part of a referenced body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContentRange {
    pub offset: u64,
    pub data: Vec<u8>,
    /// Where the next read starts.
    pub next_offset: u64,
    pub eof: bool,
    /// The whole body's size.
    pub size: u64,
}

/// Reads part of a referenced body over one connection.
pub async fn read_content_range(
    conn: &Connection,
    machine: &MachineId,
    conversation: &ConversationId,
    content: &ContentRef,
    offset: u64,
    max_bytes: u64,
) -> Result<ContentRange, AgentError> {
    let mut out = Vec::with_capacity(max_bytes.min(16 * 1024 * 1024) as usize);
    let mut at = offset;
    loop {
        let want = (max_bytes - out.len() as u64).min(CHUNK_MAX_BYTES);
        let v = conn
            .request(
                AGENT_CONTENT_READ,
                json!({"machine_id": machine, "conversation_id": conversation, "content_id": content.id,
                       "version": content.version, "offset": at, "max_bytes": want}),
            )
            .await?;
        let r: ContentReadResult = serde_json::from_value(v).map_err(|e| AgentError::Protocol(e.to_string()))?;
        let data = base64::engine::general_purpose::STANDARD
            .decode(r.data_base64.as_bytes())
            .map_err(|e| AgentError::Protocol(e.to_string()))?;
        out.extend_from_slice(&data);
        let done = r.eof || r.next_offset <= at || out.len() as u64 >= max_bytes;
        at = r.next_offset;
        if done {
            return Ok(ContentRange { offset, data: out, next_offset: at, eof: r.eof, size: r.size });
        }
    }
}

/// Reads a referenced body whole over one connection.
pub async fn read_content(conn: &Connection, machine: &MachineId, conversation: &ConversationId, content: &ContentRef) -> Result<Vec<u8>, AgentError> {
    let mut out = Vec::with_capacity(content.size.min(16 * 1024 * 1024) as usize);
    let mut offset = 0u64;
    loop {
        let v = conn
            .request(
                AGENT_CONTENT_READ,
                json!({"machine_id": machine, "conversation_id": conversation, "content_id": content.id,
                       "version": content.version, "offset": offset, "max_bytes": CHUNK_MAX_BYTES}),
            )
            .await?;
        let r: ContentReadResult = serde_json::from_value(v).map_err(|e| AgentError::Protocol(e.to_string()))?;
        let data = base64::engine::general_purpose::STANDARD
            .decode(r.data_base64.as_bytes())
            .map_err(|e| AgentError::Protocol(e.to_string()))?;
        out.extend_from_slice(&data);
        if r.eof || r.next_offset <= offset {
            return Ok(out);
        }
        offset = r.next_offset;
    }
}

/// `agent.watch` params.
fn watch_params(sh: &Shared) -> Value {
    let p = AgentWatchParams {
        machine_id: sh.machine.clone(),
        conversation_id: sh.conversation.clone(),
        limit: sh.opts.limit,
        view: sh.opts.view,
        preload: sh.opts.preload,
    };
    serde_json::to_value(p).expect("encodable")
}

/// `agent.history` params: the page before `before`, in the watch's view.
fn history_params(sh: &Shared, generation: String, before: yahui_protocol::agent::HistoryCursor, limit: Option<u32>) -> Value {
    let p = AgentHistoryParams {
        machine_id: sh.machine.clone(),
        conversation_id: sh.conversation.clone(),
        generation,
        before,
        limit,
        view: sh.opts.view,
    };
    serde_json::to_value(p).expect("encodable")
}

/// `agent.items` params for the first page; `None`: nothing asked.
fn items_params(sh: &Shared, generation: String, query: ItemsQuery, head: bool, since: Option<Revision>) -> Option<AgentItemsParams> {
    let (ids, runs) = match query {
        ItemsQuery::Ids(ids) => (ids, Vec::new()),
        ItemsQuery::Runs(runs) => (Vec::new(), runs),
    };
    (!ids.is_empty() || !runs.is_empty()).then(|| AgentItemsParams {
        machine_id: sh.machine.clone(),
        conversation_id: sh.conversation.clone(),
        generation,
        ids,
        runs,
        head,
        since,
        before: None,
        limit: None,
    })
}

/// Reads `agent.items` pages from the end (`fetch`), handing each to
/// `merge`, the next asked with the page's `before` while it says
/// `has_more`. Returns what `merge` counted.
async fn follow_items<F, Fut>(
    mut p: AgentItemsParams,
    mut fetch: F,
    mut merge: impl FnMut(AgentItemsResult) -> Result<usize, AgentError>,
) -> Result<usize, AgentError>
where
    F: FnMut(AgentItemsParams) -> Fut,
    Fut: std::future::Future<Output = Result<AgentItemsResult, AgentError>>,
{
    let mut n = 0;
    loop {
        let r = fetch(p.clone()).await?;
        let next = r.page.before.clone().filter(|_| r.page.has_more);
        n += merge(r)?;
        match next {
            // A cursor that does not move would ask for the same page again.
            Some(b) if p.before.as_ref() != Some(&b) => p.before = Some(b),
            _ => return Ok(n),
        }
    }
}

/// Merges an `agent.items` page into the state and notes its items as
/// changed; returns how many it carried. No state (before the first
/// snapshot): nothing.
fn merge_items_into(state: Option<&mut ConversationState>, log: &mut ItemLog, r: AgentItemsResult) -> Result<usize, AgentError> {
    let Some(s) = state else { return Ok(0) };
    let ids: Vec<ItemId> = r.items.iter().map(|i| i.id.clone()).collect();
    s.merge_items(r)?;
    for id in &ids {
        log.touch(id);
    }
    Ok(ids.len())
}

impl Client {
    /// Watches a conversation on `machine` in the full view; the state is
    /// kept current until the returned watch is dropped.
    pub fn watch_agent(&self, machine: &MachineId, conversation: &ConversationId, limit: Option<u32>) -> AgentWatch {
        self.watch_agent_with(machine, conversation, WatchOptions { limit, ..WatchOptions::default() })
    }

    /// Watches a conversation on `machine` as `opts` says; the state is
    /// kept current until the returned watch is dropped.
    pub fn watch_agent_with(&self, machine: &MachineId, conversation: &ConversationId, opts: WatchOptions) -> AgentWatch {
        let (events, _) = broadcast::channel(256);
        let shared = Arc::new(Shared {
            client: self.clone(),
            machine: machine.clone(),
            conversation: conversation.clone(),
            opts,
            state: Mutex::new(None),
            log: Mutex::new(ItemLog::default()),
            outbox: Mutex::new(Outbox::default()),
            current: Mutex::new(None),
            events,
            stopped: std::sync::atomic::AtomicBool::new(false),
            refresh: tokio::sync::Notify::new(),
        });
        // Watching is part of the trace the caller works for (`pane.open`).
        let task = crate::trace::spawn(run(Arc::downgrade(&shared)));
        let records = tokio::spawn(follow_records(Arc::downgrade(&shared), self.subscribe()));
        AgentWatch { shared, task, records }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    /// Watch again after a pause.
    Again(String),
    /// Stop for good.
    Stop(String),
}

async fn run(weak: Weak<Shared>) {
    let mut pause = Duration::from_millis(0);
    loop {
        if !pause.is_zero() {
            tokio::time::sleep(pause).await;
        }
        let Some(sh) = weak.upgrade() else { return };
        if sh.stopped.load(std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        match once(&sh).await {
            Outcome::Again(reason) => {
                debug!(conversation = %sh.conversation, %reason, "agent watch: watching again");
                let _ = sh.events.send(AgentWatchEvent::Resync { reason });
                pause = (pause * 2).clamp(Duration::from_millis(200), Duration::from_secs(5));
            }
            Outcome::Stop(reason) => {
                let _ = sh.events.send(AgentWatchEvent::Closed { reason });
                return;
            }
        }
    }
}

/// One watch: subscribe, take the snapshot, apply events until something
/// breaks.
async fn once(sh: &Arc<Shared>) -> Outcome {
    // Unregister a previous watch.
    if let Some(c) = sh.current.lock().unwrap().take() {
        sh.client.agent_routes().lock().unwrap().unregister(conn_key(&c.conn), &c.watch_id);
        let conn = c.conn.clone();
        let wid = c.watch_id.clone();
        tokio::spawn(async move {
            let _ = conn.request("watch.close", json!({"watch_id": wid})).await;
        });
    }
    let Some(conn) = sh.client.route_conn(&sh.machine) else {
        return Outcome::Again("no route to the machine".into());
    };
    let (tx, mut rx) = mpsc::unbounded_channel();
    let v = match conn.request(AGENT_WATCH, watch_params(sh)).await {
        Ok(v) => v,
        Err(e) => return after_refusal(e.code().as_deref(), sh.opts.preload, e.to_string()),
    };
    let r: AgentWatchResult = match serde_json::from_value(v) {
        Ok(r) => r,
        Err(e) => return Outcome::Stop(format!("undecodable watch result: {e}")),
    };
    sh.client.agent_routes().lock().unwrap().register(conn_key(&conn), r.watch_id.as_str(), tx);
    let state = match ConversationState::from_snapshot(r.snapshot) {
        Ok(s) => s,
        Err(e) => return Outcome::Again(format!("snapshot rejected: {e}")),
    };
    let revision = state.revision().to_string();
    let (agent, account, limits) = crate::usage::reading(&state);
    {
        let mut st = sh.state.lock().unwrap();
        *st = Some(state);
        sh.log.lock().unwrap().reset();
    }
    sh.client.offer_usage(&sh.machine, &agent, account.as_deref(), &limits);
    *sh.current.lock().unwrap() = Some(Current {
        conn: conn.clone(),
        watch_id: r.watch_id.to_string(),
        cache_epoch: r.cache_epoch.clone(),
        seq: 0,
    });
    let _ = sh.events.send(AgentWatchEvent::Snapshot { revision });
    sh.settle();
    // The machine's route can move to a better hub (direct to the machine
    // after via the Mac, step 2) while this connection lives on: the watch
    // then follows it (a resync on the new route).
    let mut route_check = tokio::time::interval(Duration::from_millis(500));
    route_check.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        let ev = tokio::select! {
            ev = rx.recv() => ev,
            _ = conn.closed() => return Outcome::Again("connection closed".into()),
            _ = sh.refresh.notified() => return Outcome::Again("a send ended unconfirmed".into()),
            _ = route_check.tick() => {
                let moved = sh
                    .client
                    .route_conn(&sh.machine)
                    .is_some_and(|c| !Arc::ptr_eq(&c, &conn));
                if moved {
                    return Outcome::Again("route moved".into());
                }
                continue;
            }
        };
        let Some(raw) = ev else {
            return Outcome::Again("watch route dropped".into());
        };
        let Ok(we) = serde_json::from_value::<WatchEvent<Value>>(raw) else {
            return Outcome::Again("undecodable event".into());
        };
        {
            let mut cur = sh.current.lock().unwrap();
            let Some(c) = cur.as_mut() else { return Outcome::Again("stopped".into()) };
            let seq = we.seq.to_u64().unwrap_or(0);
            if we.cache_epoch != c.cache_epoch {
                return Outcome::Again("cache epoch changed".into());
            }
            if seq != c.seq + 1 {
                return Outcome::Again(format!("seq gap: expected {}, got {seq}", c.seq + 1));
            }
            c.seq = seq;
        }
        match AgentEvent::from_watch_event(&we) {
            Ok(AgentEvent::Patch(p)) => {
                let mut st = sh.state.lock().unwrap();
                let Some(s) = st.as_mut() else { return Outcome::Again("no state".into()) };
                if let Err(e) = s.apply_patch(&p) {
                    return Outcome::Again(format!("patch rejected: {e}"));
                }
                // New session facts: the rate limits among them go to the client's usage book.
                let usage = p.info.is_some().then(|| crate::usage::reading(s));
                sh.log.lock().unwrap().patched(&p);
                let _ = sh.events.send(AgentWatchEvent::Patched { revision: p.revision.to_string() });
                drop(st);
                if let Some((agent, account, limits)) = usage {
                    sh.client.offer_usage(&sh.machine, &agent, account.as_deref(), &limits);
                }
                sh.settle();
            }
            Ok(AgentEvent::Reset(r)) => return Outcome::Again(format!("reset: {}", r.reason)),
            Ok(AgentEvent::Other { r#type, data }) => {
                if r#type == "watch.closed" {
                    return after_close(data.get("reason").and_then(Value::as_str).unwrap_or("closed"));
                }
            }
            Err(e) => return Outcome::Again(format!("undecodable event: {e}")),
        }
    }
}

/// After `agent.watch` was refused with `code`: the conversation is gone or
/// not allowed (for good), or a preload found no reader free
/// (`resource_limit`: for good, the source never releases a reader for a
/// preload, 03.03 §8.2); anything else is watched again.
fn after_refusal(code: Option<&str>, preload: bool, message: String) -> Outcome {
    match code {
        Some("target_stale") | Some("forbidden") | Some("protocol_unavailable") => Outcome::Stop(message),
        Some("resource_limit") if preload => Outcome::Stop("resource_limit".into()),
        _ => Outcome::Again(message),
    }
}

/// After `watch.closed` with `reason`: watched again, except a watch the
/// source ended to make room for another (`evicted`, 03.03 §8.2), which
/// ends for good (its `Closed` reason is `evicted`).
fn after_close(reason: &str) -> Outcome {
    match reason {
        "evicted" => Outcome::Stop(reason.to_owned()),
        _ => Outcome::Again(format!("watch closed: {reason}")),
    }
}

// ---------------------------------------------------------------------------
// Sending: prompt and stop, the outbox

/// Why an intent could not be submitted at all (nothing was recorded).
#[derive(Debug, thiserror::Error)]
pub enum SendError {
    /// The watch has no state yet.
    #[error("the conversation is not loaded yet")]
    NotLoaded,
    /// No agent process is bound to the conversation now.
    #[error("no agent process is bound to this conversation")]
    NotBound,
    /// Nothing to submit ([`AgentWatch::retry`]): `not_unconfirmed` (no
    /// such entry, or its delivery is not in doubt), `not_supported`;
    /// ([`AgentWatch::send_anyway`]) `not_overridable`.
    #[error("{message}")]
    Cannot { code: &'static str, message: String },
    #[error(transparent)]
    Submit(#[from] SubmitError),
}

/// A submitted intent: its command id and the receipt known when the
/// submission returned (`pending` while the record is not final; the rest
/// arrives through [`AgentWatchEvent::Outbox`]).
#[derive(Debug, Clone)]
pub struct Sent {
    pub command_id: CommandId,
    pub receipt: Receipt,
    pub command: Option<Command>,
}

/// One message an `agent.edit_queued` took back out of the agent's queue,
/// for the composer: this client's own prompt (its text and attachments as
/// sent; its outbox entry is gone) or, for one typed in the terminal, the
/// text as the agent's screen showed it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TakenBack {
    pub text: String,
    pub attachments: Vec<yahui_protocol::agent::AttachmentId>,
    /// The outbox entry it was (this client's prompt), if any.
    pub command_id: Option<CommandId>,
}

impl AgentWatch {
    /// What this client sent on this conversation and still has to account
    /// for, in the order sent (03.03 §9).
    pub fn outbox(&self) -> Vec<OutboxEntry> {
        self.shared.outbox.lock().unwrap().entries().cloned().collect()
    }

    /// Sends a prompt (`prompt.submit`) to the conversation's bound agent
    /// process. Returns the outbox entry with its receipt as known when the
    /// submission returned (it may still be `pending`; the final record
    /// arrives later through [`AgentWatchEvent::Outbox`]). Never resent.
    pub async fn send_prompt(&self, text: &str, timeout: Duration) -> Result<Sent, SendError> {
        self.send(prompt_intent(text, vec![], false), timeout).await
    }

    /// Sends a prompt with attachments (ids of [`AgentWatch::attach`]
    /// results, in order): the source writes their paths into the text the
    /// agent receives, in the agent's own syntax; `text` may be empty.
    /// Refusals as for a prompt, plus `attachment_unknown`,
    /// `attachment_expired`, `attachment_incomplete`, `too_many`,
    /// `not_supported`.
    pub async fn send_prompt_with_attachments(&self, text: &str, attachments: Vec<yahui_protocol::agent::AttachmentId>, timeout: Duration) -> Result<Sent, SendError> {
        self.send(prompt_intent(text, attachments, false), timeout).await
    }

    /// A prompt as [`AgentWatch::send_prompt_with_attachments`] sends it,
    /// with `force`: "Send anyway" (03.03 §9), by the user's explicit
    /// choice after a refusal or while Send is off for a reason that may be
    /// overridden. The source skips its screen and state gates and pastes
    /// the text and presses the submit key, adding to any draft in the
    /// agent's input box; every other check stands. Tracked as any send.
    pub async fn send_prompt_with(&self, text: &str, attachments: Vec<yahui_protocol::agent::AttachmentId>, force: bool, timeout: Duration) -> Result<Sent, SendError> {
        self.send(prompt_intent(text, attachments, force), timeout).await
    }

    /// "Send anyway" on a refused prompt of the outbox whose refusal may be
    /// overridden (`error.details.overridable`, 03.03 §9): the same text
    /// and attachments again as a new command with `force`, which takes
    /// the refused entry's place. The refused command is never resent. An
    /// entry that is not such a refusal is refused `not_overridable`; if
    /// the new command cannot be submitted, the entry stays as it was.
    pub async fn send_anyway(&self, command_id: &CommandId, timeout: Duration) -> Result<Sent, SendError> {
        let entry = {
            let mut ob = self.shared.outbox.lock().unwrap();
            let Some(e) = ob.get(command_id.as_str()) else {
                return Err(SendError::Cannot { code: "not_overridable", message: "no such entry".to_owned() });
            };
            forced(e)?;
            ob.dismiss(command_id.as_str()).expect("present")
        };
        let intent = forced(&entry).expect("checked");
        match self.send(intent, timeout).await {
            Ok(sent) => Ok(sent),
            Err(e) => {
                self.shared.outbox.lock().unwrap().put_back(entry);
                let _ = self.shared.events.send(AgentWatchEvent::Outbox);
                Err(e)
            }
        }
    }

    /// The target attachments of this conversation are made for (its
    /// terminal and binding now); `None` when no agent process is bound.
    pub fn attachment_target(&self) -> Option<yahui_protocol::attachment::AttachmentTarget> {
        self.with_state(|s| {
            let c = s.conversation();
            Some(yahui_protocol::attachment::AttachmentTarget {
                terminal_id: c.terminal_id.clone()?,
                conversation_id: c.id.clone(),
                binding_token: c.binding.clone()?,
            })
        })?
    }

    /// What the composer may attach now (`None`: nothing).
    pub fn attachment_policy(&self) -> Option<yahui_protocol::agent::AttachmentPolicy> {
        self.with_state(|s| s.capabilities().attachments.clone())?
    }

    /// Attaches a file or bytes for this conversation (see
    /// [`crate::attachment`]).
    pub fn attach(&self, source: crate::attachment::AttachmentSource) -> Result<crate::attachment::Attachment, SendError> {
        let target = self.attachment_target().ok_or(SendError::NotBound)?;
        Ok(self.shared.client.attach(&self.shared.machine, target, source))
    }

    /// Stops the agent's running turn (`agent.interrupt`): its stop key,
    /// once. "Stopped" is learned from the agent's state and record.
    pub async fn stop(&self, timeout: Duration) -> Result<Sent, SendError> {
        self.send(AgentIntent::Interrupt(Interrupt {}), timeout).await
    }

    /// Sends the messages the agent holds before its turn ends
    /// (`agent.steer`, the agent's own gesture: agy's alt+m sends every held
    /// message, as one, at the turn's next opening; Claude Code's ctrl+enter
    /// at once); the outbox entries read `Steer` while the agent shows them on
    /// their way. Refused with `nothing_held` when the screen shows none.
    pub async fn steer(&self, timeout: Duration) -> Result<Sent, SendError> {
        self.send(AgentIntent::Steer(Steer {}), timeout).await
    }

    /// Takes a held message back to edit it (`agent.edit_queued`: the
    /// agent's own gesture, then its input box emptied). `text`: the held
    /// message's text (an outbox prompt's, or as `live.queue` shows it).
    /// Delivered, the messages that came back, in the agent's order (the
    /// agent may give back more than the one asked for: agy and Claude Code
    /// give back all); this client's own prompts among them leave the
    /// outbox and come back with their text and attachments as sent.
    /// Refused (`nothing_held`, `draft_present`, ...): nothing pressed, none.
    pub async fn edit_queued(&self, text: &str, timeout: Duration) -> Result<(Sent, Vec<TakenBack>), SendError> {
        let sent = self.send(AgentIntent::EditQueued(EditQueued { text: text.to_owned() }), timeout).await?;
        let taken: Vec<String> = match (&sent.receipt, sent.command.as_ref().and_then(|c| c.result.clone())) {
            (Receipt::Delivered, Some(v)) => serde_json::from_value::<EditQueuedResult>(v).map(|r| r.taken).unwrap_or_default(),
            _ => return Ok((sent, Vec::new())),
        };
        Ok((sent, self.take_back_entries(&taken)))
    }

    /// The outbox prompts the agent gave back (matched by text, each once),
    /// taken out of the outbox; texts that are not this client's as shown.
    fn take_back_entries(&self, taken: &[String]) -> Vec<TakenBack> {
        let mut out = Vec::new();
        let mut ob = self.shared.outbox.lock().unwrap();
        let prompts: Vec<(CommandId, PromptSubmit)> = ob
            .entries()
            .filter_map(|e| match &e.intent {
                AgentIntent::Prompt(p) if e.shown_by.is_none() && (e.receipt() == Receipt::Delivered || e.unconfirmed.is_some()) => Some((e.command_id.clone(), p.clone())),
                _ => None,
            })
            .collect();
        let mut used: Vec<CommandId> = Vec::new();
        for t in taken {
            match prompts.iter().find(|(id, p)| !used.contains(id) && yahui_protocol::agent::held_text_matches(t, &p.text)) {
                Some((id, p)) => {
                    used.push(id.clone());
                    out.push(TakenBack { text: p.text.clone(), attachments: p.attachments.clone(), command_id: Some(id.clone()) });
                }
                None => out.push(TakenBack { text: t.clone(), attachments: Vec::new(), command_id: None }),
            }
        }
        for id in &used {
            ob.dismiss(id.as_str());
        }
        drop(ob);
        if !used.is_empty() {
            let _ = self.shared.events.send(AgentWatchEvent::Outbox);
        }
        out
    }

    /// Answers a pending request (`request.answer`) with one of its
    /// options. A terminal agent's source reads the screen first and
    /// presses keys only if the dialog there is this request; the receipt
    /// is `delivered` (keys sent; `AnswerResult.confirmed` says whether the
    /// dialog went away), `refused` (nothing answered: `request_gone`,
    /// `request_changed`, `option_gone`, `answer_in_terminal`, …) or
    /// `unknown` (the confirming key's delivery was cut). `answers`: empty
    /// for a request answered by one option; for one that takes every
    /// question together (`answer_by: questions`) one entry per question,
    /// with `option_id` its submit option (03.03 §9).
    pub async fn answer(
        &self,
        request_id: &str,
        option_id: &str,
        text: Option<String>,
        answers: Vec<AnswerItem>,
        timeout: Duration,
    ) -> Result<Sent, SendError> {
        self.send(answer_intent(request_id, option_id, text, answers), timeout).await
    }

    /// Changes the conversation's model or effort (`setting.set`) to one
    /// of the values `agent.commands` lists. The source types the agent's
    /// own session-scoped command and confirms it from the record or the
    /// screen (`SettingResult` in the record's result); the chip follows
    /// the agent's state.
    pub async fn set_setting(&self, category: SettingCategory, value: &str, timeout: Duration) -> Result<Sent, SendError> {
        self.send(AgentIntent::Setting(SettingSet { category, value: value.into() }), timeout).await
    }

    /// Checks which session takes input (`agent.verify_session`, offered
    /// while the capabilities list it: `session_moved`, `session_unclear`).
    /// The source types the agent's own command that names its session,
    /// reads the id, closes the panel and binds the terminal to that session
    /// when it is exactly one the process holds. Delivered: the record's
    /// result is a `VerifySessionResult` (`verified` with the conversation
    /// bound now, or `not_verified` with its reason); the capabilities and
    /// the terminal's chat binding follow. Refused before any key: the
    /// capability reasons (`draft_present`, `menu_open`, ...).
    pub async fn verify_session(&self, timeout: Duration) -> Result<Sent, SendError> {
        self.send(AgentIntent::VerifySession(VerifySession {}), timeout).await
    }

    /// `agent.commands`: the agent's slash commands (built-in table, the
    /// user's and the project's files) and its model / effort choices.
    /// Read on demand; nothing is cached here.
    pub async fn commands(&self) -> Result<AgentCommandsResult, AgentError> {
        let v = self
            .shared
            .client
            .call(
                &self.shared.machine,
                AGENT_COMMANDS,
                json!({"machine_id": self.shared.machine, "conversation_id": self.shared.conversation}),
            )
            .await?;
        serde_json::from_value(v).map_err(|e| AgentError::Protocol(e.to_string()))
    }

    /// `agent.reread`: Retry on the gap item `gap` (03.03 §8). The source
    /// reads the record again; when the gap reads now it resets the
    /// conversation and this watch watches again (`Resync`, then the
    /// `Snapshot` without the gap). Otherwise nothing changes and the result
    /// says why. Not loaded yet: `gap_gone` (no gap is known).
    pub async fn reread(&self, gap: &ItemId) -> Result<AgentRereadResult, AgentError> {
        let gen = self.shared.state.lock().unwrap().as_ref().map(|s| s.conversation().generation.clone());
        let Some(generation) = gen else {
            return Ok(AgentRereadResult { outcome: RereadOutcome::NotRecovered, reason: Some(RereadReason::GapGone), generation: String::new() });
        };
        let v = self
            .shared
            .client
            .call(
                &self.shared.machine,
                AGENT_REREAD,
                json!({"machine_id": self.shared.machine, "conversation_id": self.shared.conversation,
                       "generation": generation, "item_id": gap}),
            )
            .await?;
        serde_json::from_value(v).map_err(|e| AgentError::Protocol(e.to_string()))
    }

    async fn send(&self, intent: AgentIntent, timeout: Duration) -> Result<Sent, SendError> {
        let sh = &self.shared;
        let (conv_id, terminal, token) = self
            .with_state(|s| {
                let c = s.conversation();
                (c.id.clone(), c.terminal_id.clone(), c.binding.clone())
            })
            .ok_or(SendError::NotLoaded)?;
        let (Some(terminal), Some(token)) = (terminal, token) else {
            return Err(SendError::NotBound);
        };
        let runtime_epoch = sh.client.catalog(&sh.machine).and_then(|c| {
            let t = c.state.terminal(terminal.as_str())?;
            c.state.runtime(t.runtime_id.as_str()).map(|r| r.epoch.clone())
        });
        let target = AgentTarget {
            conversation_id: conv_id,
            binding_token: token,
            runtime_epoch,
        };
        let id = new_command_id();
        let params = intent.to_submit(sh.machine.clone(), id.clone(), terminal, &target);
        {
            // Lock order: outbox, then state.
            let mut ob = sh.outbox.lock().unwrap();
            let st = sh.state.lock().unwrap();
            ob.track(id.clone(), intent, st.as_ref().ok_or(SendError::NotLoaded)?);
        }
        let _ = sh.events.send(AgentWatchEvent::Outbox);
        let rec = match sh.client.submit_params(params, timeout).await {
            Ok(o) => Some(o.command),
            // Followed: the final record arrives as `Event::CommandResolved`.
            Err(SubmitError::Timeout { last, .. }) => last.map(|b| *b),
            Err(e) => {
                // Refused before the source recorded it (a view-only device,
                // no route): nothing to account for.
                sh.outbox.lock().unwrap().dismiss(id.as_str());
                let _ = sh.events.send(AgentWatchEvent::Outbox);
                return Err(SendError::Submit(e));
            }
        };
        if let Some(rec) = &rec {
            sh.on_command(rec);
        }
        Ok(Sent {
            receipt: rec.as_ref().map_or(Receipt::Pending, Receipt::of),
            command_id: id,
            command: rec,
        })
    }

    /// Asks the journal again for a command's record ("Check status").
    pub async fn check(&self, command_id: &CommandId) -> Result<Command, AgentError> {
        let rec = self.shared.client.command_get(&self.shared.machine, command_id).await?;
        self.shared.on_command(&rec);
        Ok(rec)
    }

    /// The user dealt with an unknown outcome (looked at the terminal):
    /// `command.resolve` frees the terminal for new input, and the entry
    /// leaves the outbox. Nothing is resent.
    pub async fn resolve(&self, command_id: &CommandId) -> Result<Command, AgentError> {
        let v = self
            .shared
            .client
            .call(
                &self.shared.machine,
                COMMAND_RESOLVE,
                json!({"machine_id": self.shared.machine, "command_id": command_id}),
            )
            .await?;
        let rec: Command = serde_json::from_value(v).map_err(|e| AgentError::Protocol(e.to_string()))?;
        self.shared.on_command(&rec);
        self.dismiss(command_id);
        Ok(rec)
    }

    /// "Retry" on an entry whose delivery could not be confirmed
    /// ([`OutboxEntry::unconfirmed`]): the same intent (a prompt's text and
    /// attachments as sent) is submitted again as a new command, which
    /// takes the entry's place. The user's choice; never done by itself.
    /// `edit_queued` (its messages come back to the composer) and answers
    /// (the request card is where to answer) are not retried here:
    /// refused with `not_supported`, and an entry that is not unconfirmed
    /// with `not_unconfirmed`. If the new command cannot be submitted, the
    /// entry stays as it was.
    pub async fn retry(&self, command_id: &CommandId, timeout: Duration) -> Result<Sent, SendError> {
        let entry = {
            let mut ob = self.shared.outbox.lock().unwrap();
            let refuse = |code: &'static str, msg: &str| SendError::Cannot { code, message: msg.to_owned() };
            let Some(e) = ob.get(command_id.as_str()) else {
                return Err(refuse("not_unconfirmed", "no such entry"));
            };
            if e.unconfirmed.is_none() {
                return Err(refuse("not_unconfirmed", "this send was not left unconfirmed"));
            }
            if matches!(e.intent, AgentIntent::EditQueued(_) | AgentIntent::Answer(_)) {
                return Err(refuse("not_supported", "this send cannot be retried from here"));
            }
            ob.dismiss(command_id.as_str()).expect("present")
        };
        let intent = entry.intent.clone();
        match self.send(intent, timeout).await {
            Ok(sent) => Ok(sent),
            Err(e) => {
                self.shared.outbox.lock().unwrap().put_back(entry);
                let _ = self.shared.events.send(AgentWatchEvent::Outbox);
                Err(e)
            }
        }
    }

    /// The user message that showed a delivered prompt that has left the
    /// outbox.
    pub fn shown(&self, command_id: &CommandId) -> Option<yahui_protocol::agent::ItemId> {
        self.shared.outbox.lock().unwrap().shown(command_id.as_str()).cloned()
    }

    /// Removes an entry the user acknowledged (a refused send).
    pub fn dismiss(&self, command_id: &CommandId) -> Option<OutboxEntry> {
        let e = self.shared.outbox.lock().unwrap().dismiss(command_id.as_str());
        if e.is_some() {
            let _ = self.shared.events.send(AgentWatchEvent::Outbox);
        }
        e
    }
}

impl Shared {
    /// A journal record of a tracked command: update and settle.
    fn on_command(&self, rec: &Command) {
        let changed = {
            let mut ob = self.outbox.lock().unwrap();
            if ob.get(rec.id.as_str()).is_none() {
                return;
            }
            ob.on_command(rec);
            if let Some(s) = self.state.lock().unwrap().as_ref() {
                ob.settle(s);
            }
            true
        };
        if changed {
            let _ = self.events.send(AgentWatchEvent::Outbox);
        }
    }

    /// The client stopped following a command of this conversation without
    /// a final record: its entry reads "Couldn't confirm delivery", and the
    /// conversation is read again so the record can settle it.
    fn on_unconfirmed(&self, id: &CommandId, reason: &str) {
        let changed = {
            let mut ob = self.outbox.lock().unwrap();
            let changed = ob.unconfirmed(id.as_str(), reason);
            if changed {
                if let Some(s) = self.state.lock().unwrap().as_ref() {
                    ob.settle(s);
                }
            }
            changed
        };
        if changed {
            let _ = self.events.send(AgentWatchEvent::Outbox);
            self.refresh.notify_one();
        }
    }

    /// The state changed: drop what it now accounts for.
    fn settle(&self) {
        let changed = {
            let mut ob = self.outbox.lock().unwrap();
            if ob.is_empty() {
                return;
            }
            // Left, held, steering or unseen: the client shows it.
            match self.state.lock().unwrap().as_ref() {
                Some(s) => ob.settle(s),
                None => false,
            }
        };
        if changed {
            let _ = self.events.send(AgentWatchEvent::Outbox);
        }
    }
}

/// The `prompt.submit` intent; `force`: send anyway (03.03 §9).
fn prompt_intent(text: &str, attachments: Vec<yahui_protocol::agent::AttachmentId>, force: bool) -> AgentIntent {
    AgentIntent::Prompt(PromptSubmit { text: text.to_owned(), attachments, delivery: None, force })
}

/// The intent "Send anyway" sends for an outbox entry: its prompt (text and
/// attachments as sent) with `force`, only for a prompt refused with
/// `overridable`.
fn forced(e: &OutboxEntry) -> Result<AgentIntent, SendError> {
    let refuse = |m: &str| SendError::Cannot { code: "not_overridable", message: m.to_owned() };
    let AgentIntent::Prompt(p) = &e.intent else { return Err(refuse("only a message can be sent anyway")) };
    match e.receipt() {
        Receipt::Refused { overridable: true, .. } => Ok(prompt_intent(&p.text, p.attachments.clone(), true)),
        _ => Err(refuse("this send was not refused for a reason that may be overridden")),
    }
}

/// The `request.answer` intent: a request's option, its text, and the
/// answer of each question when they are taken together.
fn answer_intent(request_id: &str, option_id: &str, text: Option<String>, answers: Vec<AnswerItem>) -> AgentIntent {
    AgentIntent::Answer(RequestAnswer { request_id: request_id.into(), option_id: option_id.into(), text, answers })
}

/// Feeds the journal records the client learns later (`command.updated`,
/// followed commands) into the watch's outbox.
async fn follow_records(weak: Weak<Shared>, mut events: broadcast::Receiver<Event>) {
    loop {
        let ev = events.recv().await;
        let Some(sh) = weak.upgrade() else { return };
        match ev {
            Ok(Event::CommandUpdated { command }) | Ok(Event::CommandResolved { command, .. }) => sh.on_command(&command),
            Ok(Event::CommandUnconfirmed { machine, id, reason }) if machine == sh.machine => sh.on_unconfirmed(&id, reason.as_str()),
            Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
            Err(broadcast::error::RecvError::Closed) => return,
        }
    }
}

#[cfg(test)]
mod force_tests {
    use super::{forced, prompt_intent, SendError};
    use serde_json::json;
    use yahui_protocol::agent::{ConversationState, Outbox};
    use yahui_protocol::command::Command;
    use yahui_protocol::CommandId;

    fn state() -> ConversationState {
        let snap = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../yahui-protocol/tests/fixtures/agent/conversation_snapshot.json"
        )))
        .unwrap();
        ConversationState::from_snapshot(snap).unwrap()
    }

    fn refused(id: &str, details: serde_json::Value) -> Command {
        serde_json::from_value(json!({
            "id": id, "kind": "prompt.submit", "state": "failed",
            "created_at": "2026-01-02T03:04:05Z", "dispatch_deadline": "2026-01-02T03:04:05Z", "updated_at": "2026-01-02T03:04:05Z",
            "target": {"terminal_id": "term-1"}, "result": null,
            "error": {"code": "capability_unavailable", "message": "not typed", "retry": "never", "details": details}
        }))
        .unwrap()
    }

    /// "Send anyway" (03.03 §9): a prompt carries `force` only when asked,
    /// and only a prompt refused with `overridable` is sent again, with its
    /// text and attachments and `force`.
    #[test]
    fn a_prompt_is_forced_only_when_asked_and_only_after_an_overridable_refusal() {
        assert_eq!(prompt_intent("hi", vec![], false).input(), json!({"text": "hi"}));
        assert_eq!(prompt_intent("hi", vec!["att-1".into()], true).input(), json!({"text": "hi", "attachments": ["att-1"], "force": true}));

        let st = state();
        let mut ob = Outbox::default();
        ob.track(CommandId::new("p1"), prompt_intent("look again", vec!["att-1".into()], false), &st);
        ob.track(CommandId::new("p2"), prompt_intent("not this one", vec![], false), &st);
        ob.track(CommandId::new("p3"), prompt_intent("still on its way", vec![], false), &st);
        ob.on_command(&refused("p1", json!({"reason": "screen_unknown", "overridable": true})));
        ob.on_command(&refused("p2", json!({"reason": "session_moved"})));
        let again = forced(ob.get("p1").unwrap()).unwrap();
        assert_eq!(again.kind(), "prompt.submit");
        assert_eq!(again.input(), json!({"text": "look again", "attachments": ["att-1"], "force": true}));
        for id in ["p2", "p3"] {
            match forced(ob.get(id).unwrap()) {
                Err(SendError::Cannot { code, .. }) => assert_eq!(code, "not_overridable", "{id}"),
                other => panic!("{id}: {other:?}"),
            }
        }
    }
}

#[cfg(test)]
mod answer_tests {
    use super::answer_intent;
    use serde_json::json;
    use yahui_protocol::agent::AnswerItem;

    /// Questions answered together (`answer_by: questions`, 03.03 §9): the
    /// submit option and one entry per question go in the one intent.
    #[test]
    fn an_answer_carries_each_questions_choice() {
        let each = |q: &str, o: &str| AnswerItem { question_id: q.into(), option_ids: vec![o.into()], text: None };
        let i = answer_intent("rq_3", "submit", None, vec![each("q0", "q0o0"), each("q1", "q1o1")]);
        assert_eq!(i.kind(), "request.answer");
        assert_eq!(
            i.input(),
            json!({"request_id": "rq_3", "option_id": "submit",
                   "answers": [{"question_id": "q0", "option_ids": ["q0o0"]}, {"question_id": "q1", "option_ids": ["q1o1"]}]})
        );
        // One question's answer: as before, no `answers`.
        assert_eq!(answer_intent("rq_1", "o2", None, Vec::new()).input(), json!({"request_id": "rq_1", "option_id": "o2"}));
        // Text typed: for an option that takes it, and for a question.
        assert_eq!(
            answer_intent("rq_1", "o3", Some("typed".into()), Vec::new()).input(),
            json!({"request_id": "rq_1", "option_id": "o3", "text": "typed"})
        );
        let typed = AnswerItem { question_id: "q0".into(), option_ids: Vec::new(), text: Some("mine".into()) };
        assert_eq!(
            answer_intent("rq_3", "submit", None, vec![typed]).input(),
            json!({"request_id": "rq_3", "option_id": "submit", "answers": [{"question_id": "q0", "text": "mine"}]})
        );
    }
}

#[cfg(test)]
mod view_tests {
    //! Timeline views from the client's side (03.03 §8.1–§8.2), with the
    //! protocol's hand-written fixture `timeline_views.json`.
    use super::*;
    use crate::client::ClientOptions;
    use std::cell::RefCell;

    fn fixture(key: &str) -> Value {
        let all: Value = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../yahui-protocol/tests/fixtures/agent/timeline_views.json"
        )))
        .unwrap();
        all[key].clone()
    }

    fn shared(opts: WatchOptions) -> Shared {
        let (events, _) = broadcast::channel(4);
        Shared {
            client: Client::start(Vec::new(), ClientOptions::default()),
            machine: MachineId::from("machine-a"),
            conversation: ConversationId::from("conv-v"),
            opts,
            state: Mutex::new(None),
            log: Mutex::new(ItemLog::default()),
            outbox: Mutex::new(Outbox::default()),
            current: Mutex::new(None),
            events,
            stopped: std::sync::atomic::AtomicBool::new(false),
            refresh: tokio::sync::Notify::new(),
        }
    }

    /// A watch asks for its view, limit and preload, and its earlier pages
    /// continue its view; without options it asks as before (the full view).
    #[tokio::test]
    async fn a_watch_and_its_earlier_pages_carry_the_view() {
        let surface = shared(WatchOptions { limit: Some(20), view: TimelineView::Surface, preload: true });
        let mut preload = fixture("preload_params");
        preload["conversation_id"] = json!("conv-v");
        assert_eq!(watch_params(&surface), preload);
        let h = history_params(&surface, "g7.0".into(), "g7.0:600".to_owned().into(), Some(60));
        assert_eq!(h, json!({"machine_id": "machine-a", "conversation_id": "conv-v", "generation": "g7.0", "before": "g7.0:600", "limit": 60, "view": "surface"}));
        let plain = shared(WatchOptions::default());
        assert_eq!(watch_params(&plain), json!({"machine_id": "machine-a", "conversation_id": "conv-v"}));
        let h = history_params(&plain, "g7.0".into(), "g7.0:600".to_owned().into(), None);
        assert!(h.get("view").is_none());
        surface.client.shutdown();
        plain.client.shutdown();
    }

    /// A watch the source ended to make room is not watched again, nor a
    /// preload it refused; other ends and refusals are.
    #[test]
    fn an_evicted_watch_and_a_refused_preload_end_for_good() {
        assert_eq!(after_close("evicted"), Outcome::Stop("evicted".into()));
        assert!(matches!(after_close("resource_limit"), Outcome::Again(_)));
        assert!(matches!(after_close("closed"), Outcome::Again(_)));
        assert_eq!(after_refusal(Some("resource_limit"), true, "full".into()), Outcome::Stop("resource_limit".into()));
        assert_eq!(after_refusal(Some("resource_limit"), false, "full".into()), Outcome::Again("full".into()));
        assert_eq!(after_refusal(Some("target_stale"), false, "gone".into()), Outcome::Stop("gone".into()));
        assert_eq!(after_refusal(None, true, "lost".into()), Outcome::Again("lost".into()));
    }

    /// `load_items`: an `ids` read the page budget ended is followed with
    /// its `before` until the source says nothing is left; each page merges
    /// into the state (the whole item replaces the head it held) and its
    /// items show as changed.
    #[tokio::test]
    async fn items_are_read_page_after_page_and_merged_into_the_state() {
        let sh = shared(WatchOptions { view: TimelineView::Surface, ..WatchOptions::default() });
        let mut state = ConversationState::from_snapshot(serde_json::from_value(fixture("surface_snapshot")).unwrap()).unwrap();
        assert!(state.item("i4").unwrap().head && state.item("i2").is_none());
        let mut log = ItemLog::default();
        log.reset();
        let token = log.token();

        let ids: Vec<ItemId> = vec!["i2".to_owned().into(), "i4".to_owned().into()];
        let first = items_params(&sh, "g7.0".into(), ItemsQuery::Ids(ids.clone()), false, None).unwrap();
        // The second page: i2 whole, nothing left (hand-written from the run's head).
        let mut i2: Value = fixture("run_result")["items"][0].clone();
        i2.as_object_mut().unwrap().remove("head");
        i2["input"] = json!({"text": "{\"file_path\":\"cache/store.go\"}"});
        let last = json!({"generation": "g7.0", "items": [i2], "page": {"has_more": false, "index_state": "ready"}});
        let pages = RefCell::new(vec![last, fixture("ids_page_result")]);
        let asked = RefCell::new(Vec::new());
        let n = follow_items(
            first,
            |p| {
                asked.borrow_mut().push(serde_json::to_value(&p).unwrap());
                let r = serde_json::from_value::<AgentItemsResult>(pages.borrow_mut().pop().expect("asked once too often"));
                async move { r.map_err(|e| AgentError::Protocol(e.to_string())) }
            },
            |r| merge_items_into(Some(&mut state), &mut log, r),
        )
        .await
        .unwrap();
        assert_eq!(n, 2);
        let asked = asked.into_inner();
        assert_eq!(asked.len(), 2);
        assert_eq!(asked[0], json!({"machine_id": "machine-a", "conversation_id": "conv-v", "generation": "g7.0", "ids": ["i2", "i4"]}));
        assert_eq!(asked[1], fixture("ids_next_params"));
        // Both whole now; both changed since the token.
        assert!(!state.item("i4").unwrap().head && !state.item("i2").unwrap().head);
        let changed: Vec<String> = log.since(token).unwrap().map(|i| i.to_string()).collect();
        assert_eq!(changed, ["i4", "i2"]);
        sh.client.shutdown();
    }

    /// A page whose cursor does not move ends the read (it would be asked
    /// again forever); a page of another generation is refused.
    #[tokio::test]
    async fn a_cursor_that_does_not_move_ends_the_read_and_another_generation_is_refused() {
        let sh = shared(WatchOptions::default());
        let mut p = items_params(&sh, "g7.0".into(), ItemsQuery::Runs(vec!["w:i2".to_owned().into()]), true, Some(Revision::from(3))).unwrap();
        assert_eq!((p.head, p.since.clone(), p.ids.len(), p.runs.len()), (true, Some(Revision::from(3)), 0, 1));
        p.before = Some("g7.0:400".to_owned().into());
        let calls = RefCell::new(0);
        let n = follow_items(
            p,
            |_| {
                *calls.borrow_mut() += 1;
                let r = serde_json::from_value::<AgentItemsResult>(fixture("ids_page_result")).unwrap();
                async move { Ok(r) }
            },
            |r| Ok(r.items.len()),
        )
        .await
        .unwrap();
        assert_eq!((n, calls.into_inner()), (1, 1));
        assert!(items_params(&sh, "g7.0".into(), ItemsQuery::Ids(Vec::new()), false, None).is_none());

        let mut state = ConversationState::from_snapshot(serde_json::from_value(fixture("surface_snapshot")).unwrap()).unwrap();
        let mut other: AgentItemsResult = serde_json::from_value(fixture("ids_result")).unwrap();
        other.generation = "g7.1".into();
        assert!(matches!(merge_items_into(Some(&mut state), &mut ItemLog::default(), other), Err(AgentError::State(_))));
        assert_eq!(merge_items_into(None, &mut ItemLog::default(), serde_json::from_value(fixture("ids_result")).unwrap()).unwrap(), 0);
        sh.client.shutdown();
    }
}
