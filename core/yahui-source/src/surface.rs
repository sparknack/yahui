//! Timeline views (docs/03-agents/03.03 §8.1): what a conversation's pages
//! and patches carry in the surface view, the 128 KiB page budget of every
//! view, and the reads of `agent.items`. Pure functions over a reader's
//! [`Projection`] and its live state; `agent.rs` keeps one [`Surface`] per
//! reader that has surface watches and sends what changed between two.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use yahui_agents::projection::Projection;
use yahui_protocol::agent::{
    Item, ItemBody, ItemId, LiveState, ToolDisplay, ToolState, Turn, TurnState, WorkRun, PAGE_MAX_BYTES,
};
use yahui_protocol::{Position, Revision};

/// One entry of the surface view: an item that is not work, or a run of
/// work (its `work` item and its members, in position order).
#[derive(Debug, Clone)]
struct Entry {
    pos: u64,
    id: ItemId,
    /// The run's `work` item; `None` for an item that is not work.
    work: Option<Item>,
    members: Vec<(u64, ItemId)>,
}

/// The surface view of a projection at one revision: its entries, and the
/// members it carries beside their runs (`true`: whole, `false`: a head).
#[derive(Debug, Clone)]
pub struct Surface {
    generation: String,
    revision: u64,
    entries: Vec<Entry>,
    /// Run id → entry index.
    runs: HashMap<ItemId, usize>,
    /// Member id → entry index of its run.
    member_of: HashMap<ItemId, usize>,
    carried: BTreeMap<ItemId, bool>,
}

/// A page: items in position order (entries and the members carried beside
/// them), the turns they belong to, whether more is before them, and the
/// position of the earliest entry (the cursor).
#[derive(Debug, Clone, Default)]
pub struct Page {
    pub items: Vec<Item>,
    pub turns: Vec<Turn>,
    pub has_more: bool,
    pub first: Option<u64>,
}

fn run_id(first: &ItemId) -> ItemId {
    ItemId::from(format!("w:{first}"))
}

/// Position order; at one position a run before its first member.
fn by_position(items: &mut [Item]) {
    let not_run = |i: &Item| !matches!(i.body, ItemBody::Work(_));
    items.sort_by(|a, b| a.position.numeric_cmp(&b.position).then_with(|| not_run(a).cmp(&not_run(b))).then_with(|| a.id.cmp(&b.id)));
}

fn size(it: &Item) -> u64 {
    serde_json::to_vec(it).map_or(0, |v| v.len() as u64)
}

/// The `work` item of a run (`members` non-empty, in position order).
fn work_item(p: &Projection, members: &[(u64, ItemId)]) -> Option<Item> {
    let first = p.item(&members.first()?.1)?;
    let mut w = WorkRun {
        last_position: Position::from(members.last()?.0),
        tool_calls: 0,
        reasoning: 0,
        messages: 0,
        files_changed: None,
        added_lines: None,
        removed_lines: None,
    };
    let mut revision = first.revision.clone();
    let (mut files, mut added, mut removed, mut counted) = (0u32, 0u32, 0u32, false);
    for (_, id) in members {
        let Some(it) = p.item(id) else { continue };
        if it.revision.numeric_cmp(&revision).is_gt() {
            revision = it.revision.clone();
        }
        match &it.body {
            ItemBody::ToolCall(t) => {
                w.tool_calls += 1;
                if let Some(ToolDisplay::Diff { files: fs }) = &t.display {
                    for f in fs {
                        files += 1;
                        counted |= f.added.is_some() || f.removed.is_some();
                        added += f.added.unwrap_or(0);
                        removed += f.removed.unwrap_or(0);
                    }
                }
            }
            ItemBody::Reasoning(_) => w.reasoning += 1,
            ItemBody::PeerMessage(_) => w.messages += 1,
            _ => {}
        }
    }
    if files > 0 {
        w.files_changed = Some(files);
    }
    if counted {
        w.added_lines = Some(added);
        w.removed_lines = Some(removed);
    }
    Some(Item {
        id: run_id(&first.id),
        position: first.position.clone(),
        revision,
        turn_id: first.turn_id.clone(),
        created_at: first.created_at.clone(),
        head: false,
        body: ItemBody::Work(w),
    })
}

/// The turns of `items`, and the current turn for the newest page.
fn turns_for(p: &Projection, items: &[Item], newest: bool) -> Vec<Turn> {
    let mut wanted: BTreeSet<&str> = items.iter().filter_map(|i| i.turn_id.as_ref().map(|t| t.as_str())).collect();
    if newest {
        if let Some(t) = p.current_turn_id() {
            wanted.insert(t.as_str());
        }
    }
    let mut turns: Vec<Turn> = wanted.into_iter().filter_map(|t| p.turn(t).cloned()).collect();
    turns.sort_by(|a, b| a.position.numeric_cmp(&b.position).then_with(|| a.id.cmp(&b.id)));
    turns
}

/// Takes entries from the newest back (`rev`: each entry's position and
/// items) until `limit` entries, or until the next would take the page past
/// [`PAGE_MAX_BYTES`] (at least one entry).
fn take(rev: impl Iterator<Item = (u64, Vec<Item>)>, limit: usize) -> (Vec<Item>, bool, Option<u64>) {
    let mut out = Vec::new();
    let (mut n, mut bytes, mut first) = (0usize, 0u64, None);
    for (pos, items) in rev {
        let b: u64 = items.iter().map(size).sum();
        if n == limit || (n > 0 && bytes + b > PAGE_MAX_BYTES) {
            by_position(&mut out);
            return (out, true, first);
        }
        n += 1;
        bytes += b;
        first = Some(pos);
        out.extend(items);
    }
    by_position(&mut out);
    (out, false, first)
}

/// A page of the full view: every item whole, before `before`, at most
/// `limit` items and about [`PAGE_MAX_BYTES`].
pub fn full_page(p: &Projection, before: Option<u64>, limit: usize) -> Page {
    let all = p.items_in_order();
    let rev = all
        .into_iter()
        .rev()
        .filter_map(|it| p.position_of(&it.id).map(|pos| (pos, it)))
        .filter(|(pos, _)| before.is_none_or(|b| *pos < b))
        .map(|(pos, it)| (pos, vec![it.clone()]));
    let (items, has_more, first) = take(rev, limit);
    let turns = turns_for(p, &items, before.is_none());
    Page { items, turns, has_more, first }
}

impl Surface {
    /// The surface view of `p` with `live` (what the members it carries
    /// depend on: running calls, tasks, pending requests).
    pub fn new(p: &Projection, live: Option<&LiveState>) -> Surface {
        let mut entries: Vec<Entry> = Vec::new();
        for it in p.items_in_order() {
            let Some(pos) = p.position_of(&it.id) else { continue };
            if !it.is_work() {
                entries.push(Entry { pos, id: it.id.clone(), work: None, members: Vec::new() });
                continue;
            }
            // A run: work of one turn with nothing else between.
            let joins = entries
                .last()
                .and_then(|e| e.members.first())
                .and_then(|(_, m)| p.item(m))
                .is_some_and(|m| m.turn_id == it.turn_id);
            if joins {
                entries.last_mut().expect("checked").members.push((pos, it.id.clone()));
            } else {
                entries.push(Entry { pos, id: run_id(&it.id), work: None, members: vec![(pos, it.id.clone())] });
            }
        }
        let mut runs = HashMap::new();
        let mut member_of = HashMap::new();
        for (i, e) in entries.iter_mut().enumerate() {
            if e.members.is_empty() {
                continue;
            }
            e.work = work_item(p, &e.members);
            runs.insert(e.id.clone(), i);
            for (_, m) in &e.members {
                member_of.insert(m.clone(), i);
            }
        }
        let mut s = Surface {
            generation: p.generation().to_owned(),
            revision: p.revision(),
            entries,
            runs,
            member_of,
            carried: BTreeMap::new(),
        };
        s.carried = s.carry(p, live);
        s
    }

    /// Whether this view was built from `p` as it is now.
    pub fn is_current(&self, p: &Projection) -> bool {
        self.generation == p.generation() && self.revision == p.revision()
    }

    /// The members carried beside their runs (docs/03-agents/03.03 §8.1).
    fn carry(&self, p: &Projection, live: Option<&LiveState>) -> BTreeMap<ItemId, bool> {
        let mut c: BTreeMap<ItemId, bool> = BTreeMap::new();
        let head = |c: &mut BTreeMap<ItemId, bool>, id: &ItemId| {
            if self.member_of.contains_key(id) {
                c.entry(id.clone()).or_insert(false);
            }
        };
        if let Some(turn) = p.current_turn_id() {
            // Its preparing and running calls.
            for id in p.turn_item_ids(turn) {
                if let Some(Item { body: ItemBody::ToolCall(t), .. }) = p.item(id) {
                    if matches!(t.state, ToolState::Preparing | ToolState::Running) {
                        head(&mut c, id);
                    }
                }
            }
            // While it runs, the last member of its last run (the
            // "Thinking" step a running turn's fold shows).
            let running = p.current_turn().is_some_and(|t| t.state == TurnState::Running);
            let last = self.entries.iter().rev().filter(|_| running).find(|e| {
                e.work.as_ref().is_some_and(|w| w.turn_id.as_ref() == Some(turn))
            });
            if let Some((_, id)) = last.and_then(|e| e.members.last()) {
                head(&mut c, id);
            }
        }
        // Members a carried item names.
        for e in self.entries.iter().filter(|e| e.members.is_empty()) {
            match p.item(&e.id).map(|i| &i.body) {
                Some(ItemBody::Hook(h)) => {
                    if let Some(t) = &h.target {
                        head(&mut c, t);
                    }
                }
                Some(ItemBody::TaskNotice(n)) => {
                    if let Some(t) = &n.launched_by {
                        head(&mut c, t);
                    }
                }
                _ => {}
            }
        }
        if let Some(live) = live {
            // Calls whose task has not finished.
            for t in live.tasks.iter().filter(|t| !t.state.is_final()) {
                if let Some(id) = &t.launched_by {
                    head(&mut c, id);
                }
            }
            // A pending request's call, whole (its card draws the diff or plan).
            for r in &live.requests {
                if let Some(id) = r.tool_call.as_ref().filter(|id| self.member_of.contains_key(*id)) {
                    c.insert(id.clone(), true);
                }
            }
        }
        c
    }

    /// A member in the form it is carried in.
    fn form(p: &Projection, id: &ItemId, whole: bool) -> Option<Item> {
        let it = p.item(id)?;
        Some(if whole { it.clone() } else { it.to_head() })
    }

    /// An entry's items: the item, or the run's `work` item and the members
    /// carried beside it.
    fn entry_items(&self, p: &Projection, e: &Entry) -> Vec<Item> {
        match &e.work {
            None if e.members.is_empty() => p.item(&e.id).cloned().into_iter().collect(),
            None => Vec::new(),
            Some(w) => {
                let mut v = vec![w.clone()];
                for (_, m) in &e.members {
                    if let Some(whole) = self.carried.get(m) {
                        v.extend(Self::form(p, m, *whole));
                    }
                }
                v
            }
        }
    }

    /// A page of the surface view before `before`: `limit` entries (the
    /// members carried beside them not counted), about [`PAGE_MAX_BYTES`].
    /// The newest page also carries a pending request's call wherever its
    /// run is.
    pub fn page(&self, p: &Projection, before: Option<u64>, limit: usize) -> Page {
        let rev = self
            .entries
            .iter()
            .rev()
            .filter(|e| before.is_none_or(|b| e.pos < b))
            .map(|e| (e.pos, self.entry_items(p, e)));
        let (mut items, has_more, first) = take(rev, limit);
        if before.is_none() {
            let held: BTreeSet<ItemId> = items.iter().map(|i| i.id.clone()).collect();
            for (id, _) in self.carried.iter().filter(|(id, whole)| **whole && !held.contains(*id)) {
                items.extend(Self::form(p, id, true));
            }
            by_position(&mut items);
        }
        let turns = turns_for(p, &items, before.is_none());
        Page { items, turns, has_more, first }
    }

    /// What a surface patch carries going from `old` to `self` (both of
    /// the same generation), given the items the projection changed and
    /// removed: items that are not work, whole; every run whose `work` item
    /// changed; a carried member when it changed, or when it became carried
    /// (or carried whole); a member that leaves the carried set with a
    /// change, in its last form. Removed: every removed item and every run
    /// that ended.
    pub fn patch(&self, old: &Surface, p: &Projection, changed: &[Item], removed: &[ItemId]) -> (Vec<Item>, Vec<ItemId>) {
        self.diff(Some(old), &old.carried, p, changed, removed)
    }

    /// Moves this view to `p` and `live` and returns what the patch
    /// carries ([`Surface::patch`]). When the projection has not moved (only
    /// the live state did), the runs are kept and only the carried members
    /// are worked out again.
    pub fn update(&mut self, p: &Projection, live: Option<&LiveState>, changed: &[Item], removed: &[ItemId]) -> (Vec<Item>, Vec<ItemId>) {
        if self.is_current(p) {
            let old = std::mem::take(&mut self.carried);
            self.carried = self.carry(p, live);
            return self.diff(None, &old, p, changed, removed);
        }
        let new = Surface::new(p, live);
        let out = new.patch(self, p, changed, removed);
        *self = new;
        out
    }

    /// `old`: the view before, when its runs may differ.
    fn diff(&self, old: Option<&Surface>, old_carried: &BTreeMap<ItemId, bool>, p: &Projection, changed: &[Item], removed: &[ItemId]) -> (Vec<Item>, Vec<ItemId>) {
        let changed_ids: BTreeSet<&ItemId> = changed.iter().map(|i| &i.id).collect();
        let mut out: BTreeMap<ItemId, Item> = BTreeMap::new();
        for it in changed.iter().filter(|i| !i.is_work()) {
            out.insert(it.id.clone(), it.clone());
        }
        if let Some(old) = old {
            for e in &self.entries {
                let Some(w) = &e.work else { continue };
                let before = old.runs.get(&e.id).and_then(|i| old.entries[*i].work.as_ref());
                if before != Some(w) {
                    out.insert(w.id.clone(), w.clone());
                }
            }
        }
        for (id, whole) in &self.carried {
            let was = old_carried.get(id);
            if was.is_none() || (*whole && was == Some(&false)) || changed_ids.contains(id) {
                if let Some(it) = Self::form(p, id, *whole) {
                    out.insert(id.clone(), it);
                }
            }
        }
        for (id, whole) in old_carried {
            if !self.carried.contains_key(id) && changed_ids.contains(id) {
                if let Some(it) = Self::form(p, id, *whole) {
                    out.insert(id.clone(), it);
                }
            }
        }
        let mut items: Vec<Item> = out.into_values().collect();
        by_position(&mut items);
        let mut gone: Vec<ItemId> = removed.to_vec();
        if let Some(old) = old {
            gone.extend(old.runs.keys().filter(|r| !self.runs.contains_key(*r)).cloned());
        }
        gone.sort();
        gone.dedup();
        (items, gone)
    }

    /// The members of these runs in position order (runs this view does
    /// not have are left out).
    pub fn members(&self, runs: &[ItemId]) -> Vec<(u64, ItemId)> {
        let mut v: Vec<(u64, ItemId)> = runs
            .iter()
            .filter_map(|r| self.runs.get(r))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .flat_map(|i| self.entries[*i].members.iter().cloned())
            .collect();
        v.sort();
        v
    }
}

/// Items of `list` (positions and ids, in position order) for
/// `agent.items`: those above `since`, whole or as heads, paged from the
/// end before `before` (`limit` items, about [`PAGE_MAX_BYTES`]).
pub fn read_items(p: &Projection, list: &[(u64, ItemId)], head: bool, since: Option<&Revision>, before: Option<u64>, limit: usize) -> (Vec<Item>, bool, Option<u64>) {
    let rev = list
        .iter()
        .rev()
        .filter(|(pos, _)| before.is_none_or(|b| *pos < b))
        .filter_map(|(pos, id)| p.item(id).map(|it| (*pos, it)))
        .filter(|(_, it)| since.is_none_or(|s| it.revision.numeric_cmp(s).is_gt()))
        .map(|(pos, it)| (pos, vec![if head { it.to_head() } else { it.clone() }]));
    take(rev, limit)
}

#[cfg(test)]
mod tests {
    //! Constructed projections (hand-written items, no session content) in
    //! the shape of the protocol fixture `timeline_views.json`.
    use super::*;
    use serde_json::{json, Value};

    fn body(mut v: Value) -> ItemBody {
        v["id"] = json!("x");
        v["position"] = json!("0");
        v["revision"] = json!("0");
        serde_json::from_value::<Item>(v).unwrap().body
    }

    fn msg(kind: &str, s: &str) -> ItemBody {
        body(json!({"kind": kind, "blocks": [{"type": "text", "body": {"text": s}}]}))
    }

    fn tool(name: &str, state: &str, input: &str) -> ItemBody {
        body(json!({"kind": "tool_call", "call_id": format!("call-{name}"), "name": name, "tool_kind": "other", "state": state,
            "input": {"text": input}, "output": {"text": "output text that only the open row shows"}}))
    }

    fn edit(state: &str, added: u32, removed: u32) -> ItemBody {
        body(json!({"kind": "tool_call", "call_id": "call-edit", "name": "Edit", "tool_kind": "edit", "state": state,
            "input": {"text": "{\"old\":\"a\",\"new\":\"b\"}"},
            "display": {"type": "diff", "files": [{"path": "a.go", "op": "modify", "added": added, "removed": removed, "diff": {"text": "-a\n+b\n"}}]}}))
    }

    /// t1 (ended): prompt, Read, thinking, Edit, a hook on the Edit,
    /// answer. t2 (running): prompt, two calls, a working message, a running
    /// call, the call a request is about.
    fn conversation() -> Projection {
        let mut p = Projection::new("g.0");
        let t1 = "t1".into();
        p.begin_turn("t1", 100, None, yahui_protocol::agent::TurnOriginKind::Prompt, Some("i1"));
        p.upsert_in_turn("i1", 100, None, msg("user_message", "Rename the module."), &t1);
        p.upsert_in_turn("i2", 200, None, tool("Read", "succeeded", "a.go"), &t1);
        p.upsert_in_turn("i3", 300, None, body(json!({"kind": "reasoning", "visibility": "summary", "body": {"text": "thinking text"}})), &t1);
        p.upsert_in_turn("i4", 400, None, edit("succeeded", 3, 3), &t1);
        p.upsert_in_turn("i45", 450, None, body(json!({"kind": "hook", "outcome": "passed", "event": "PostToolUse", "target": "i4"})), &t1);
        p.upsert_in_turn("i5", 500, None, msg("assistant_message", "Renamed."), &t1);
        let t2 = "t2".into();
        p.begin_turn("t2", 600, None, yahui_protocol::agent::TurnOriginKind::Prompt, Some("i6"));
        p.upsert_in_turn("i6", 600, None, msg("user_message", "Run the tests."), &t2);
        p.upsert_in_turn("i7", 700, None, tool("Bash", "succeeded", "go vet"), &t2);
        p.upsert_in_turn("i8", 800, None, tool("Bash", "succeeded", "go build"), &t2);
        p.upsert_in_turn("i9", 900, None, msg("assistant_message", "Builds; testing."), &t2);
        p.upsert_in_turn("i10", 1000, None, tool("Bash", "running", "go test"), &t2);
        p.upsert_in_turn("i11", 1100, None, edit("preparing", 1, 0), &t2);
        p.drain();
        p
    }

    fn live(request_for: Option<&str>) -> LiveState {
        let mut v = json!({"activity": {"state": "working", "observed_at": "2026-12-07T10:00:00Z", "freshness": "live"}});
        if let Some(id) = request_for {
            v["requests"] = json!([{"id": "req-1", "kind": "permission", "tool_call": id}]);
        }
        serde_json::from_value(v).unwrap()
    }

    fn shape(items: &[Item]) -> Vec<(&str, &'static str, bool)> {
        items.iter().map(|i| (i.id.as_str(), i.kind(), i.head)).collect()
    }

    fn work(items: &[Item], id: &str) -> WorkRun {
        match &items.iter().find(|i| i.id.as_str() == id).unwrap_or_else(|| panic!("no {id}")).body {
            ItemBody::Work(w) => w.clone(),
            other => panic!("{id} is {}", other.kind()),
        }
    }

    #[test]
    fn a_surface_page_carries_runs_and_the_members_it_must_show() {
        let p = conversation();
        let v = Surface::new(&p, Some(&live(Some("i11"))));
        let page = v.page(&p, None, 60);
        assert_eq!(
            shape(&page.items),
            [
                ("i1", "user_message", false),
                ("w:i2", "work", false),
                ("i4", "tool_call", true), // the hook names it
                ("i45", "hook", false),
                ("i5", "assistant_message", false),
                ("i6", "user_message", false),
                ("w:i7", "work", false),
                ("i9", "assistant_message", false),
                ("w:i10", "work", false),
                ("i10", "tool_call", true),   // running
                ("i11", "tool_call", false),  // the request's call: whole
            ]
        );
        assert_eq!((page.has_more, page.first), (false, Some(100)));
        assert_eq!(page.turns.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["t1", "t2"]);
        let w = work(&page.items, "w:i2");
        assert_eq!((w.tool_calls, w.reasoning, w.last_position.as_str()), (2, 1, "400"));
        assert_eq!((w.files_changed, w.added_lines, w.removed_lines), (Some(1), Some(3), Some(3)));
        let w = work(&page.items, "w:i10");
        assert_eq!((w.tool_calls, w.files_changed, w.added_lines, w.removed_lines), (2, Some(1), Some(1), Some(0)));
        // Only the request's call travels with its input and diff.
        for it in &page.items {
            if let ItemBody::ToolCall(t) = &it.body {
                assert_eq!(t.input.is_some(), it.id.as_str() == "i11", "{}", it.id);
            }
        }
        // The entries are counted, not the members beside them: two
        // entries are the newest run and the message before it.
        let two = v.page(&p, None, 2);
        assert_eq!(shape(&two.items), [("i9", "assistant_message", false), ("w:i10", "work", false), ("i10", "tool_call", true), ("i11", "tool_call", false)]);
        assert_eq!((two.has_more, two.first), (true, Some(900)));
        assert_eq!(two.turns.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["t2"]);
        // The page before it, as `agent.history` continues it.
        let older = v.page(&p, Some(900), 2);
        assert_eq!(shape(&older.items), [("i6", "user_message", false), ("w:i7", "work", false)]);
        // With no request the call is not carried whole; the last member of
        // the current turn's last run is still carried, as a head.
        let v = Surface::new(&p, Some(&live(None)));
        let page = v.page(&p, None, 1);
        assert_eq!(shape(&page.items), [("w:i10", "work", false), ("i10", "tool_call", true), ("i11", "tool_call", true)]);
    }

    #[test]
    fn a_surface_patch_carries_the_run_and_the_members_that_change_or_become_carried() {
        let mut p = conversation();
        let old = Surface::new(&p, Some(&live(Some("i11"))));
        // The running call fails; a new call starts after the request's.
        p.tool("i10", |t| t.state = ToolState::Failed);
        p.upsert_in_turn("i12", 1200, None, tool("Bash", "running", "go test -run X"), &"t2".into());
        let c = p.drain().unwrap();
        let new = Surface::new(&p, Some(&live(Some("i11"))));
        let (items, removed) = new.patch(&old, &p, &c.items, &c.removed_items);
        assert_eq!(
            shape(&items),
            [
                ("w:i10", "work", false),
                ("i10", "tool_call", true),  // leaves the carried set with this change
                ("i12", "tool_call", true),  // running, and the last member
            ]
        );
        assert_eq!(work(&items, "w:i10").tool_calls, 3);
        assert!(removed.is_empty());

        // An answer ends the run; a removed member and an ended run are named.
        let old = new;
        p.remove("i7");
        p.remove("i8");
        p.upsert_in_turn("i13", 1300, None, msg("assistant_message", "One test fails."), &"t2".into());
        let c = p.drain().unwrap();
        let new = Surface::new(&p, Some(&live(None)));
        let (items, removed) = new.patch(&old, &p, &c.items, &c.removed_items);
        assert_eq!(shape(&items), [("i13", "assistant_message", false)]);
        assert_eq!(removed.iter().map(|i| i.as_str()).collect::<Vec<_>>(), ["i7", "i8", "w:i7"]);

        // A request about a call already carried as a head carries it whole.
        // (Only the live state moved: the view is updated in place.)
        let mut v = new;
        let (items, removed) = v.update(&p, Some(&live(Some("i12"))), &[], &[]);
        assert_eq!(shape(&items), [("i12", "tool_call", false)]);
        assert!(removed.is_empty());
        let (items, _) = v.update(&p, Some(&live(Some("i12"))), &[], &[]);
        assert!(items.is_empty());
    }

    #[test]
    fn a_page_ends_at_the_byte_budget_with_at_least_one_entry() {
        let mut p = Projection::new("g.0");
        let big = "x".repeat(40 * 1024);
        for n in 1..=5u64 {
            p.upsert(format!("i{n}"), n * 100, None, msg("assistant_message", &big));
        }
        p.drain();
        let page = full_page(&p, None, 60);
        assert_eq!(page.items.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(), ["i3", "i4", "i5"]);
        assert_eq!((page.has_more, page.first), (true, Some(300)));
        let v = Surface::new(&p, None);
        assert_eq!(v.page(&p, None, 60).items.len(), 3);
        // One entry over the budget still makes a page.
        p.upsert("i6", 600, None, msg("assistant_message", &"y".repeat(200 * 1024)));
        p.drain();
        let page = full_page(&p, None, 60);
        assert_eq!((page.items.len(), page.has_more), (1, true));
    }

    #[test]
    fn a_runs_members_are_read_as_heads_since_a_revision_and_paged_from_the_end() {
        let mut p = conversation();
        let v = Surface::new(&p, None);
        let list = v.members(&["w:i2".into(), "w:nope".into()]);
        assert_eq!(list.iter().map(|(_, i)| i.as_str()).collect::<Vec<_>>(), ["i2", "i3", "i4"]);
        let (items, more, first) = read_items(&p, &list, true, None, None, 60);
        assert_eq!(shape(&items), [("i2", "tool_call", true), ("i3", "reasoning", true), ("i4", "tool_call", true)]);
        assert_eq!((more, first), (false, Some(200)));
        assert!(matches!(&items[1].body, ItemBody::Reasoning(r) if r.body.is_none()));
        let (items, more, first) = read_items(&p, &list, false, None, None, 2);
        assert_eq!(shape(&items), [("i3", "reasoning", false), ("i4", "tool_call", false)]);
        assert_eq!((more, first), (true, Some(300)));
        let (items, _, _) = read_items(&p, &list, false, None, Some(300), 2);
        assert_eq!(shape(&items), [("i2", "tool_call", false)]);
        // Only what changed after the revision the client holds.
        let held = p.revision();
        p.tool("i4", |t| t.state = ToolState::Failed);
        p.drain();
        let (items, _, _) = read_items(&p, &list, true, Some(&Revision::from(held)), None, 60);
        assert_eq!(shape(&items), [("i4", "tool_call", true)]);
    }
}
