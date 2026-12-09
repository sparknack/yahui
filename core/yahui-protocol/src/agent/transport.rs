//! Agent session transport: `agent.watch` (snapshot, then `agent.patch` and
//! `agent.reset` in `watch.event`), `agent.history` (earlier pages) and
//! `agent.content.read` (chunks). Like the catalog: snapshot plus live
//! patches, no event log across connections; after a reset or any reducer
//! error the client watches again.

use super::item::Item;
use super::live::LiveState;
use super::session::{Capabilities, Conversation, SessionInfo};
use super::turn::Turn;
use super::{HistoryCursor, ItemId, RequestId, TurnId};
use crate::catalog::WatchEvent;
use crate::ids::{ConversationId, MachineId, Revision, Seq, TerminalId, WatchId};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

pub const AGENT_WATCH: &str = "agent.watch";
pub const AGENT_HISTORY: &str = "agent.history";
pub const AGENT_CONTENT_READ: &str = "agent.content.read";
/// Read the conversation's record again (Retry on a `gap`).
pub const AGENT_REREAD: &str = "agent.reread";
/// The classified screen of an agent's terminal (diagnostics, CLI).
pub const AGENT_SCREEN: &str = "agent.screen";
/// `watch.event` type of a patch.
pub const AGENT_PATCH: &str = "agent.patch";
/// `watch.event` type of a reset (new generation).
pub const AGENT_RESET: &str = "agent.reset";

/// Items of the conversation by id, or the members of `work` runs, whole or
/// as heads (docs/03-agents/03.03 §8).
pub const AGENT_ITEMS: &str = "agent.items";

/// Default and maximum items per page (and ids per `agent.items`).
pub const PAGE_DEFAULT_ITEMS: u32 = 60;
pub const PAGE_MAX_ITEMS: u32 = 200;
/// A page (a watch's snapshot, `agent.history`, `agent.items`) ends once its
/// encoded items pass this many bytes (always at least one entry), whatever
/// `limit` asked; `page.has_more` says that more is there.
pub const PAGE_MAX_BYTES: u64 = 128 * 1024;

/// What of the timeline a watch or a page carries.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimelineView {
    /// Every item, whole.
    #[default]
    Full,
    /// What is drawn without opening anything: every item that is not work
    /// (`Item::is_work`), whole; each run of work as one `work` item; and
    /// the members the view carries beside their run (live calls, the last
    /// member of the current turn's last run, members a carried item or a
    /// pending request names). Docs/03-agents/03.03 §8.
    Surface,
}

impl TimelineView {
    pub fn is_full(&self) -> bool {
        *self == TimelineView::Full
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentWatchParams {
    pub machine_id: MachineId,
    pub conversation_id: ConversationId,
    /// View entries in the snapshot (default [`PAGE_DEFAULT_ITEMS`], at most
    /// [`PAGE_MAX_ITEMS`]; carried members are not counted).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
    /// The snapshot, its pages and its patches carry this view.
    #[serde(default, skip_serializing_if = "TimelineView::is_full")]
    pub view: TimelineView,
    /// Kept ahead of need (a pane not shown yet): the source never releases
    /// another reader for it (refused `resource_limit` instead) and may end
    /// it (`watch.closed`, reason `evicted`) to make room for a watch
    /// without it. The client does not watch again after such an end.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub preload: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IndexState {
    /// The whole history is indexed.
    Ready,
    /// The latest window is ready; earlier pages load on demand.
    Partial,
    /// Indexing; paging and search wait.
    Building,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageInfo {
    /// Cursor for the page before the earliest loaded item; absent at the
    /// start of the conversation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<HistoryCursor>,
    pub has_more: bool,
    pub index_state: IndexState,
}

/// The initial state of a conversation: header, metadata, live state when a
/// process is bound, capabilities, and the latest page of turns and items.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConversationSnapshot {
    pub conversation: Conversation,
    pub revision: Revision,
    pub info: SessionInfo,
    /// Absent: no agent process is bound (history only, or a finished child).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live: Option<LiveState>,
    pub capabilities: Capabilities,
    #[serde(default)]
    pub turns: Vec<Turn>,
    #[serde(default)]
    pub items: Vec<Item>,
    pub page: PageInfo,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentWatchResult {
    pub watch_id: WatchId,
    pub cache_epoch: String,
    pub seq: Seq,
    pub snapshot: ConversationSnapshot,
}

/// Appends text to a text block of a message item (streaming). Equivalent to
/// an upsert of the item with the longer text and `revision`; valid only on
/// the item at `base_revision`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextAppend {
    pub item_id: ItemId,
    /// Index into the item's blocks; must be an inline text block.
    pub block: u32,
    pub base_revision: Revision,
    pub revision: Revision,
    pub text: String,
}

/// `agent.patch` data. Items and turns are complete replacements; `live`,
/// `info`, `capabilities` and `conversation` replace the whole value when
/// present. Applied in order: removals, conversation, upserts, appends,
/// info, capabilities, live.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentPatch {
    pub conversation_id: ConversationId,
    pub generation: String,
    pub base_revision: Revision,
    pub revision: Revision,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation: Option<Conversation>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<Item>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub turns: Vec<Turn>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub appends: Vec<TextAppend>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed_items: Vec<ItemId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed_turns: Vec<TurnId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub info: Option<SessionInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<Capabilities>,
    /// Absent: unchanged. `null`: the process is no longer bound.
    #[serde(
        default,
        deserialize_with = "double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub live: Option<Option<LiveState>>,
}

fn double_option<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Option<LiveState>>, D::Error> {
    Option::<LiveState>::deserialize(d).map(Some)
}

impl AgentPatch {
    pub fn new(
        conversation_id: ConversationId,
        generation: impl Into<String>,
        base_revision: Revision,
        revision: Revision,
    ) -> Self {
        AgentPatch {
            conversation_id,
            generation: generation.into(),
            base_revision,
            revision,
            conversation: None,
            items: Vec::new(),
            turns: Vec::new(),
            appends: Vec::new(),
            removed_items: Vec::new(),
            removed_turns: Vec::new(),
            info: None,
            capabilities: None,
            live: None,
        }
    }
}

/// `agent.reset` data: the source can no longer keep item identity; the
/// client discards the conversation's state and watches again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentReset {
    pub conversation_id: ConversationId,
    pub generation: String,
    /// e.g. `file_rewritten`, `parser_changed`, `rolled_back`.
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentHistoryParams {
    pub machine_id: MachineId,
    pub conversation_id: ConversationId,
    pub generation: String,
    pub before: HistoryCursor,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
    /// The view of the watch the page continues.
    #[serde(default, skip_serializing_if = "TimelineView::is_full")]
    pub view: TimelineView,
}

/// `agent.items`: items of one generation, by id or as the members of
/// `work` runs. Exactly one of `ids` and `runs`. Either list is read in
/// position order and paged from the end like `agent.history` (`before`,
/// `limit`); the client follows `page.before` while `page.has_more`. A
/// read only: nothing is followed afterwards (a run's `revision` says when
/// its members changed).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentItemsParams {
    pub machine_id: MachineId,
    pub conversation_id: ConversationId,
    pub generation: String,
    /// These items (at most [`PAGE_MAX_ITEMS`]); ids that are not items of
    /// the generation are left out of the result.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ids: Vec<ItemId>,
    /// The members of these `work` items.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub runs: Vec<ItemId>,
    /// Heads ([`Item::to_head`]) instead of whole items.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub head: bool,
    /// Only items whose revision is higher (a run's members that changed
    /// since the client last read them).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<Revision>,
    /// The page before this cursor (a previous result's `page.before`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<HistoryCursor>,
    /// Items per page (default [`PAGE_DEFAULT_ITEMS`], at most
    /// [`PAGE_MAX_ITEMS`]); a page also ends at [`PAGE_MAX_BYTES`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

/// `agent.items` result: one page, the latest items first read. While
/// `page.has_more`, the items before `page.before` are still to be read
/// (the same request with that `before`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentItemsResult {
    pub generation: String,
    #[serde(default)]
    pub items: Vec<Item>,
    pub page: PageInfo,
}

/// One earlier page; items in position order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentHistoryResult {
    pub generation: String,
    #[serde(default)]
    pub turns: Vec<Turn>,
    #[serde(default)]
    pub items: Vec<Item>,
    pub page: PageInfo,
}

/// `agent.reread`: the source reads the conversation's record again from
/// the start, for a `gap` item of the current generation (Retry on the gap).
/// Listed in `Capabilities.available` when the source can do it. Open to
/// devices that may only view (it reads, it types nothing).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentRereadParams {
    pub machine_id: MachineId,
    pub conversation_id: ConversationId,
    pub generation: String,
    /// The gap item the user retried.
    pub item_id: ItemId,
}

crate::macros::open_enum! {
    /// What a reread did.
    pub enum RereadOutcome {
        /// The gap's records read now: the source took the new reading,
        /// sent `agent.reset` (reason `reread`) and every watch watches
        /// again; the gap is replaced by the items.
        Recovered => "recovered",
        /// Nothing changed; `reason` says why. The gap stays.
        NotRecovered => "not_recovered",
    }
}

crate::macros::open_enum! {
    /// Why a reread recovered nothing.
    pub enum RereadReason {
        /// The records still cannot be decoded.
        StillUnreadable => "still_unreadable",
        /// The item is not a gap of this generation (already replaced).
        GapGone => "gap_gone",
        /// The record could not be read at all (an I/O error).
        ReadFailed => "read_failed",
    }
}

/// `agent.reread` result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentRereadResult {
    pub outcome: RereadOutcome,
    /// Present with `not_recovered`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<RereadReason>,
    /// The generation after the reread (a new one when recovered).
    pub generation: String,
}

/// Typed `watch.event` data of an agent watch.
#[derive(Debug, Clone, PartialEq)]
pub enum AgentEvent {
    Patch(Box<AgentPatch>),
    Reset(AgentReset),
    /// Another type (e.g. `watch.closed`); handled by the generic watch code.
    Other {
        r#type: String,
        data: Value,
    },
}

impl AgentEvent {
    pub fn from_watch_event(e: &WatchEvent<Value>) -> Result<AgentEvent, serde_json::Error> {
        Ok(match e.r#type.as_str() {
            AGENT_PATCH => AgentEvent::Patch(Box::new(AgentPatch::deserialize(&e.data)?)),
            AGENT_RESET => AgentEvent::Reset(AgentReset::deserialize(&e.data)?),
            other => AgentEvent::Other {
                r#type: other.to_owned(),
                data: e.data.clone(),
            },
        })
    }
}

/// `agent.screen`: reads the terminal's visible screen once and classifies
/// it with the bound agent's screen reader. The result carries no screen
/// content beyond a dialog's title, question, subject and options (a draft's
/// text is never returned).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentScreenParams {
    pub machine_id: MachineId,
    pub terminal_id: TerminalId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentScreenResult {
    pub terminal_id: TerminalId,
    /// The agent kind whose reader classified the screen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    /// The backend's agent status at the read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    /// The classified screen: `{state: input|menu|dialog|unknown, …}`
    /// (yahui-agents `ScreenState`); absent when the agent has no reader.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screen: Option<serde_json::Value>,
    /// The request the dialog is, when it is one (`live.requests[].id`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<RequestId>,
    /// Milliseconds the read took.
    pub read_ms: u64,
}

#[cfg(test)]
mod tests {
    //! Timeline views (docs/03-agents/03.03 §8): wire shapes, heads and the
    //! reducer's merge of whole items and heads.
    use super::*;
    use crate::agent::item::ItemBody;
    use crate::agent::state::{AgentStateError, ConversationState};
    use serde::de::DeserializeOwned;
    use std::fmt::Debug;

    fn fixture(key: &str) -> Value {
        let all: Value = serde_json::from_str(include_str!("../../tests/fixtures/agent/timeline_views.json")).unwrap();
        all[key].clone()
    }

    /// Decodes, re-encodes to the same JSON, decodes again to the same value.
    fn exact<T: DeserializeOwned + Serialize + PartialEq + Debug>(key: &str) -> T {
        let v = fixture(key);
        let typed: T = serde_json::from_value(v.clone()).unwrap_or_else(|e| panic!("decode {key}: {e}"));
        assert_eq!(serde_json::to_value(&typed).unwrap(), v, "{key} re-encodes differently");
        typed
    }

    fn item(items: &[Item], id: &str) -> Item {
        items.iter().find(|i| i.id.as_str() == id).unwrap_or_else(|| panic!("no item {id}")).clone()
    }

    #[test]
    fn view_params_round_trip_and_default_to_the_full_view() {
        let w: AgentWatchParams = exact("watch_params");
        assert_eq!((w.view, w.preload, w.limit), (TimelineView::Surface, false, Some(60)));
        let p: AgentWatchParams = exact("preload_params");
        assert!(p.preload && p.view == TimelineView::Surface);
        let h: AgentHistoryParams = exact("history_params");
        assert_eq!(h.view, TimelineView::Surface);
        // Without `view` and `preload`: the full view, not kept ahead; both left out when encoded.
        let plain = serde_json::json!({"machine_id": "machine-a", "conversation_id": "conv-v"});
        let d: AgentWatchParams = serde_json::from_value(plain.clone()).unwrap();
        assert_eq!((d.view, d.preload), (TimelineView::Full, false));
        assert_eq!(serde_json::to_value(&d).unwrap(), plain);
        let r: AgentItemsParams = exact("run_params");
        assert_eq!((r.runs.len(), r.ids.len(), r.head, r.since.is_none()), (1, 0, true, true));
        let s: AgentItemsParams = exact("run_since_params");
        assert_eq!(s.since, Some(Revision::from(11)));
        let i: AgentItemsParams = exact("ids_params");
        assert!(!i.head && i.runs.is_empty());
    }

    #[test]
    fn an_ids_read_past_the_page_budget_says_what_is_left_and_continues_with_before() {
        // The first page carried only i4 (the budget ended it): the result
        // says more is there, and before which position.
        let first: AgentItemsResult = exact("ids_page_result");
        assert!(first.page.has_more);
        assert_eq!(first.page.before.as_ref().map(|c| c.as_str()), Some("g7.0:400"));
        // The client asks the same ids again with that cursor.
        let next: AgentItemsParams = exact("ids_next_params");
        assert_eq!((next.ids.len(), next.before.as_ref().map(|c| c.as_str())), (2, Some("g7.0:400")));
        // A result without `page` is not an `agent.items` result.
        let mut v = fixture("ids_result");
        v.as_object_mut().unwrap().remove("page");
        assert!(serde_json::from_value::<AgentItemsResult>(v).is_err());
    }

    #[test]
    fn a_surface_snapshot_carries_runs_and_the_members_it_must_show() {
        let s: ConversationSnapshot = exact("surface_snapshot");
        let kinds: Vec<(&str, &str, bool)> = s.items.iter().map(|i| (i.id.as_str(), i.kind(), i.head)).collect();
        assert_eq!(
            kinds,
            [
                ("i1", "user_message", false),
                ("w:i2", "work", false),
                ("i4", "tool_call", true),          // named by the hook: a head
                ("i45", "hook", false),
                ("i5", "assistant_message", false),
                ("i6", "user_message", false),
                ("w:i7", "work", false),
                ("i9", "assistant_message", false), // working messages are text: carried whole
                ("w:i10", "work", false),
                ("i10", "tool_call", true),         // a live call: a head
                ("i11", "tool_call", false),        // the pending request's call: whole
            ]
        );
        let ItemBody::Work(w) = &item(&s.items, "w:i2").body else { panic!("not a run") };
        assert_eq!((w.tool_calls, w.reasoning, w.messages, w.files_changed), (2, 1, 0, Some(1)));
        assert_eq!(w.last_position.as_str(), "400");
        // Only work has a head; a run, a message and a hook are not work.
        for (id, work) in [("i4", true), ("i10", true), ("i11", true), ("w:i2", false), ("i9", false), ("i45", false)] {
            assert_eq!(item(&s.items, id).is_work(), work, "{id}");
        }
        let p: AgentPatch = exact("surface_patch");
        assert_eq!(p.items.iter().map(|i| (i.kind(), i.head)).collect::<Vec<_>>(), [("work", false), ("tool_call", true)]);
    }

    #[test]
    fn a_head_leaves_out_the_bodies_and_keeps_the_row() {
        let whole: AgentItemsResult = exact("ids_result");
        let run: AgentItemsResult = exact("run_result");
        assert!(!run.page.has_more && !whole.page.has_more);
        let full = item(&whole.items, "i4");
        let head = full.to_head();
        assert_eq!(head, item(&run.items, "i4"));
        assert_eq!(head.to_head(), head);
        // Bodies are what makes a whole item large: the head is the row.
        assert!(serde_json::to_vec(&head).unwrap().len() < serde_json::to_vec(&full).unwrap().len());
        // A message or a hook has no head: it comes back whole.
        let s: ConversationSnapshot = exact("surface_snapshot");
        for id in ["i5", "i45", "w:i2"] {
            assert_eq!(item(&s.items, id).to_head(), item(&s.items, id));
        }
        // A message between agents is work only inside a turn.
        let mut peer: Item = serde_json::from_value(serde_json::json!({
            "id": "p1", "position": "5", "revision": "1", "kind": "peer_message", "state": "delivered",
            "body": {"text": "numbers are in"}})).unwrap();
        assert!(!peer.is_work() && peer.to_head() == peer);
        peer.turn_id = Some("t1".to_owned().into());
        let h = peer.to_head();
        assert!(h.head && matches!(&h.body, ItemBody::PeerMessage(m) if m.body.is_none()));
    }

    #[test]
    fn a_head_never_hides_the_whole_item_of_the_same_revision() {
        let mut st = ConversationState::from_snapshot(exact("surface_snapshot")).unwrap();
        assert!(st.item("i4").unwrap().head);
        // The whole item of the same revision replaces the head.
        st.merge_items(exact("ids_result")).unwrap();
        assert!(!st.item("i4").unwrap().head);
        // A run read as heads afterwards keeps it whole, and adds the members not held.
        st.merge_items(exact("run_result")).unwrap();
        assert!(!st.item("i4").unwrap().head);
        assert!(st.item("i2").unwrap().head && st.item("i3").unwrap().head);
        // A newer head does replace it (the details read are stale): the client reads them again.
        let mut newer = st.item("i4").unwrap().to_head();
        newer.revision = Revision::from(14);
        let mut p = AgentPatch::new(st.conversation().id.clone(), "g7.0", st.revision().clone(), Revision::from(13));
        p.items = vec![newer];
        st.apply_patch(&p).unwrap();
        assert!(st.item("i4").unwrap().head);
        // A head in a patch at the same revision does not hide the whole item either.
        let whole_i11 = st.item("i11").unwrap().clone();
        let mut p = AgentPatch::new(st.conversation().id.clone(), "g7.0", Revision::from(13), Revision::from(14));
        p.items = vec![whole_i11.to_head()];
        st.apply_patch(&p).unwrap();
        assert_eq!(st.item("i11").unwrap(), &whole_i11);
        // The surface patch: the run moves, the live call's head ends.
        let mut p: AgentPatch = exact("surface_patch");
        p.base_revision = Revision::from(14);
        p.revision = Revision::from(15);
        st.apply_patch(&p).unwrap();
        assert_eq!(st.item("w:i10").unwrap().revision, Revision::from(13));
        // A read of another generation is refused: the client watches again.
        let mut other: AgentItemsResult = exact("run_result");
        other.generation = "g7.1".into();
        assert!(matches!(st.merge_items(other), Err(AgentStateError::GenerationMismatch { .. })));
    }
}
