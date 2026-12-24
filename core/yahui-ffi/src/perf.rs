//! The data path that feeds the GUI, measured with constructed data.
//!
//! `cargo test -p yahui-ffi --release --lib perf:: -- --ignored --nocapture --test-threads=1`
//! prints one row per scenario: time per operation, heap allocations per
//! operation, bytes lowered across the FFI per operation (what Swift then
//! decodes) and items encoded. The table in `PERF.md` next to this file is
//! the record. Timings are a local guide only; the regression guards at the
//! bottom (not ignored) count items and bytes, never time.
//!
//! Each scenario follows the real path step by step: the notification's
//! bytes as the connection reads them, the router's and the watch's
//! decoding, the reducer, and what Swift pulls through the FFI on the
//! resulting event (`ConversationSession.refresh`, `AppModel.flush`).

use crate::agent::{self as fa};
use serde_json::{json, Value};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;
use yahui_protocol::agent::{AgentEvent, AgentPatch, ConversationSnapshot, ConversationState};
use yahui_protocol::catalog::{CatalogPatch, CatalogState, WatchEvent};

struct Counting;
static ALLOCS: AtomicU64 = AtomicU64::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
        System.alloc(l)
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        System.dealloc(p, l)
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
        System.realloc(p, l, n)
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

/// Bytes Swift receives for `v` (UniFFI's own lowering).
fn lowered<T: uniffi::Lower<crate::UniFfiTag>>(v: T) -> usize {
    let mut buf = Vec::new();
    T::write(v, &mut buf);
    buf.len()
}

// ---------------------------------------------------------------------------
// Constructed data

const WORDS: &str = "the build directory holds every object file and the linker output, so removing it forces a full rebuild of ";

fn text(len: usize) -> String {
    WORDS.chars().cycle().take(len).collect()
}

/// Item `i` of a conversation: a prompt every ten items, then tool calls
/// and answers; the last of each ten is an answer.
fn item(i: usize) -> Value {
    let base = json!({"id": format!("i{i}"), "position": format!("{}", (i + 1) * 100), "revision": "1",
                      "turn_id": format!("t{}", i / 10), "created_at": "2026-11-26T10:00:01Z"});
    let mut o = base.as_object().unwrap().clone();
    let extra = match i % 10 {
        0 => json!({"kind": "user_message", "blocks": [{"type": "text", "body": {"text": text(80)}}]}),
        1..=5 => json!({"kind": "tool_call", "call_id": format!("call-{i}"), "name": "Bash", "tool_kind": "execute",
                        "state": "succeeded", "summary": text(60), "display": {"type": "shell", "command": text(60)}}),
        _ => json!({"kind": "assistant_message", "phase": "answer", "blocks": [{"type": "text", "body": {"text": text(400)}}]}),
    };
    o.extend(extra.as_object().unwrap().clone());
    Value::Object(o)
}

fn turn(t: usize, n: usize) -> Value {
    let last = (t + 1) * 10 >= n;
    json!({"id": format!("t{t}"), "position": format!("{}", t * 1000 + 100), "revision": "1",
           "state": if last { "running" } else { "ended" }, "origin": {"kind": "prompt", "item_id": format!("i{}", t * 10)},
           "started_at": "2026-11-26T10:00:01Z", "ended_at": "2026-11-26T10:00:09Z"})
}

fn live(label: &str) -> Value {
    json!({"activity": {"state": "working", "observed_at": "2026-11-26T10:00:01Z", "freshness": "live", "label": label}})
}

/// A conversation of `n` items (`n / 10` turns), the last answer streaming.
fn snapshot(n: usize, from: usize) -> Value {
    let items: Vec<Value> = (from..n).map(item).collect();
    let turns: Vec<Value> = (from / 10..n.div_ceil(10)).map(|t| turn(t, n)).collect();
    json!({"conversation": {"id": "conv-p", "machine_id": "m1", "agent": {"kind": "claude", "name": "Claude"},
                            "generation": "g1", "terminal_id": "term-1", "binding": "b1"},
           "revision": "1000", "info": {"title": "Perf", "cwd": "/Users/example/src"}, "live": live("Writing"),
           "capabilities": {"available": ["prompt.submit", "agent.interrupt", "request.answer"]},
           "turns": turns, "items": items, "page": {"has_more": from > 0, "index_state": "ready", "before": if from > 0 { json!("cur") } else { Value::Null }}})
}

fn state(n: usize) -> ConversationState {
    ConversationState::from_snapshot(serde_json::from_value(snapshot(n, 0)).unwrap()).unwrap()
}

/// The notification bytes of an `agent.patch` as the connection reads them.
fn notification(seq: u64, data: Value) -> Vec<u8> {
    serde_json::to_vec(&json!({"jsonrpc": "2.0", "method": "watch.event",
        "params": {"watch_id": "w1", "cache_epoch": "e1", "seq": seq.to_string(), "type": "agent.patch", "data": data}}))
    .unwrap()
}

fn append_patch(st: &ConversationState, n: usize, k: u64) -> Vec<u8> {
    let id = format!("i{}", n - 1);
    let rev = st.item(&id).unwrap().revision.clone();
    let next: u64 = rev.as_str().parse::<u64>().unwrap() + 1;
    notification(k, json!({"conversation_id": "conv-p", "generation": "g1", "base_revision": st.revision(),
        "revision": (st.revision().as_str().parse::<u64>().unwrap() + 1).to_string(),
        "appends": [{"item_id": id, "block": 0, "base_revision": rev, "revision": next.to_string(), "text": " and more"}]}))
}

fn live_patch(st: &ConversationState, k: u64) -> Vec<u8> {
    notification(k, json!({"conversation_id": "conv-p", "generation": "g1", "base_revision": st.revision(),
        "revision": (st.revision().as_str().parse::<u64>().unwrap() + 1).to_string(), "live": live(&format!("step {k}"))}))
}

/// Connection → router → watch: the decoding steps of the real path.
fn decode(bytes: &[u8]) -> AgentPatch {
    let mut n: Value = serde_json::from_slice(bytes).unwrap();
    let raw = crate::perf::route(&mut n);
    let we: WatchEvent<Value> = serde_json::from_value(raw).unwrap();
    match AgentEvent::from_watch_event(&we).unwrap() {
        AgentEvent::Patch(p) => *p,
        _ => unreachable!(),
    }
}

/// What the hub loop and `AgentRoutes::offer` do with the params (moved).
fn route(n: &mut Value) -> Value {
    n.get_mut("params").map(Value::take).unwrap_or(Value::Null)
}

// ---------------------------------------------------------------------------
// What Swift pulls on a conversation event (`ChatSession.refresh`)

/// The reader's side (`ChatSession`): what it already holds and its token;
/// with the watch's item log (`AgentWatch`), which the bench keeps here.
#[derive(Clone)]
struct Reader {
    known: std::collections::HashMap<String, fa::ItemStamp>,
    token: Option<u64>,
    /// The turns it sent last.
    turns: Option<String>,
    log: yahui_client::ItemLog,
    /// The watch's (`ConversationWatch`).
    turns_cache: std::sync::Arc<fa::TurnsCache>,
}

impl Reader {
    /// A snapshot was installed.
    fn new() -> Self {
        let mut log = yahui_client::ItemLog::default();
        log.reset();
        Reader { known: Default::default(), token: None, turns: None, log, turns_cache: Default::default() }
    }
}

struct Pulled {
    ffi_bytes: usize,
    items: usize,
    stamps: usize,
    page_bytes: usize,
}

fn pull(st: &ConversationState, r: &mut Reader) -> Pulled {
    let h = r.turns_cache.header(r.log.turns_version(), st);
    // `ChatSession.refresh` leaves the turns out when they are the ones it sent last.
    let turns_changed = r.turns.as_deref() != Some(h.turns_json.as_str());
    if turns_changed {
        r.turns = Some(h.turns_json.clone());
    }
    let page_head = if turns_changed { h.turns_json.len() } else { 0 } + h.info_json.len() + h.live_json.as_ref().map_or(4, String::len)
        + h.capabilities_json.len() + h.conversation_json.len();
    let mut ffi_bytes = lowered(h);
    let changes = fa::item_changes(r.log.changes(r.token), st);
    r.token = Some(changes.token);
    let nstamps = changes.stamps.len();
    // Swift's diff (`ChatSession.refresh`), stood in for here.
    let mut changed = Vec::new();
    for s in &changes.stamps {
        if r.known.get(&s.id) != Some(s) {
            changed.push(s.id.clone());
            r.known.insert(s.id.clone(), s.clone());
        }
    }
    for id in &changes.removed {
        r.known.remove(id);
    }
    ffi_bytes += lowered(changes);
    let items: Vec<fa::ConversationItem> = changed.iter().filter_map(|id| st.item(id)).map(fa::item_record).collect();
    let n = items.len();
    let page_bytes = page_head + items.iter().map(|i| i.json.len()).sum::<usize>();
    ffi_bytes += lowered(items);
    Pulled { ffi_bytes, items: n, stamps: nstamps, page_bytes }
}

// ---------------------------------------------------------------------------
// Running

struct Row {
    name: String,
    us: f64,
    allocs: f64,
    ffi_bytes: usize,
    page_bytes: usize,
    items: usize,
    stamps: usize,
}

fn run(name: &str, iters: u32, mut op: impl FnMut() -> Pulled) -> Row {
    run_with(name, iters, || (), |()| op())
}

/// `setup` runs before each operation and is not measured.
fn run_with<S>(name: &str, iters: u32, mut setup: impl FnMut() -> S, mut op: impl FnMut(S) -> Pulled) -> Row {
    // One warm-up.
    let _ = op(setup());
    let (mut us, mut allocs) = (0.0, 0u64);
    let mut last = None;
    for _ in 0..iters {
        let s = setup();
        let a0 = ALLOCS.load(Ordering::Relaxed);
        let t0 = Instant::now();
        last = Some(op(s));
        us += t0.elapsed().as_secs_f64() * 1e6;
        allocs += ALLOCS.load(Ordering::Relaxed) - a0;
    }
    let us = us / iters as f64;
    let allocs = allocs as f64 / iters as f64;
    let p = last.unwrap();
    Row { name: name.into(), us, allocs, ffi_bytes: p.ffi_bytes, page_bytes: p.page_bytes, items: p.items, stamps: p.stamps }
}

fn print(rows: &[Row]) {
    println!("| scenario | µs/op | allocs/op | FFI bytes/op | page bytes/op | items encoded | stamps crossing |");
    println!("|---|---:|---:|---:|---:|---:|---:|");
    for r in rows {
        println!("| {} | {:.1} | {:.0} | {} | {} | {} | {} |", r.name, r.us, r.allocs, r.ffi_bytes, r.page_bytes, r.items, r.stamps);
    }
}

fn delta_rows(n: usize, iters: u32) -> Vec<Row> {
    let mut rows = Vec::new();
    // A streaming text delta for one message.
    let mut st = state(n);
    let mut r = Reader::new();
    pull(&st, &mut r);
    let mut k = 0u64;
    rows.push(run(&format!("text delta, {n} items"), iters, || {
        k += 1;
        let bytes = append_patch(&st, n, k);
        let p = decode(&bytes);
        st.apply_patch(&p).unwrap();
        r.log.patched(&p);
        pull(&st, &mut r)
    }));
    // A live-state change.
    rows.push(run(&format!("live-state change, {n} items"), iters, || {
        k += 1;
        let bytes = live_patch(&st, k);
        let p = decode(&bytes);
        st.apply_patch(&p).unwrap();
        r.log.patched(&p);
        pull(&st, &mut r)
    }));
    // A text delta while a stop is in the outbox (the outbox settles on
    // every patch).
    let mut ob = yahui_protocol::agent::Outbox::default();
    ob.track("c1".into(), yahui_protocol::agent::AgentIntent::Interrupt(yahui_protocol::agent::Interrupt {}), &st);
    rows.push(run(&format!("text delta + outbox settle (stop), {n} items"), iters, || {
        k += 1;
        let bytes = append_patch(&st, n, k);
        let p = decode(&bytes);
        st.apply_patch(&p).unwrap();
        r.log.patched(&p);
        ob.settle(&st);
        pull(&st, &mut r)
    }));
    // The same while a prompt waits to be shown (it looks for its item).
    let prompt = yahui_protocol::agent::PromptSubmit { text: "not shown yet".into(), attachments: vec![], delivery: None, force: false };
    ob.track("c2".into(), yahui_protocol::agent::AgentIntent::Prompt(prompt), &st);
    rows.push(run(&format!("text delta + outbox settle (prompt), {n} items"), iters, || {
        k += 1;
        let bytes = append_patch(&st, n, k);
        let p = decode(&bytes);
        st.apply_patch(&p).unwrap();
        r.log.patched(&p);
        ob.settle(&st);
        pull(&st, &mut r)
    }));
    rows
}

fn open_rows(n: usize, iters: u32) -> Vec<Row> {
    let mut rows = Vec::new();
    // Opening: the watch's snapshot (Swift asks for 200 items) and the first pull.
    let snap = serde_json::to_vec(&json!({"jsonrpc": "2.0", "id": 1, "result": {"watch_id": "w1", "cache_epoch": "e1", "seq": "0",
        "snapshot": snapshot(n, n - 200)}}))
    .unwrap();
    rows.push(run(&format!("open: snapshot of 200 (of {n}) + first pull"), iters, || {
        let v: Value = serde_json::from_slice(&snap).unwrap();
        let r: yahui_protocol::agent::AgentWatchResult = serde_json::from_value(v["result"].clone()).unwrap();
        let st = ConversationState::from_snapshot(r.snapshot).unwrap();
        pull(&st, &mut Reader::new())
    }));
    // An earlier page of 200 merged into a conversation already holding n - 200.
    let page: ConversationSnapshot = serde_json::from_value(snapshot(n, n - 200)).unwrap();
    let hist = serde_json::to_vec(&json!({"jsonrpc": "2.0", "id": 2, "result": {"generation": "g1",
        "items": page.items, "turns": page.turns, "page": {"has_more": true, "index_state": "ready", "before": "cur2"}}}))
    .unwrap();
    let base = ConversationState::from_snapshot(serde_json::from_value(snapshot(n - 200, 0)).unwrap()).unwrap();
    let mut reader = Reader::new();
    pull(&base, &mut reader);
    let setup = || {
        let mut r = reader.clone();
        r.turns_cache = Default::default();
        (base.clone(), r)
    };
    let mut kept = Vec::new();
    rows.push(run_with(&format!("load earlier: page of 200 into {}", n - 200), iters, setup, |(mut st, mut rd)| {
        let v: Value = serde_json::from_slice(&hist).unwrap();
        let page: yahui_protocol::agent::AgentHistoryResult = serde_json::from_value(v["result"].clone()).unwrap();
        let ids: Vec<_> = page.items.iter().map(|i| i.id.clone()).collect();
        st.merge_history(page).unwrap();
        for id in &ids {
            rd.log.touch(id);
        }
        rd.log.turns_touched();
        let p = pull(&st, &mut rd);
        // Dropped after the measurement: the watch keeps its state.
        kept.push((st, rd));
        p
    }));
    rows
}

// --- Catalog and sidebar ---------------------------------------------------

/// A machine with 5 workspaces × 10 tabs, one terminal pane each (50 panes).
fn catalog(m: usize) -> CatalogState {
    let mid = format!("m{m}");
    let rt = format!("rt-{m}");
    let (mut ws, mut tabs, mut panes, mut terms) = (vec![], vec![], vec![], vec![]);
    for w in 0..5 {
        let wid = format!("{mid}-w{w}");
        let mut tab_ids = vec![];
        for t in 0..10 {
            let tid = format!("{wid}-t{t}");
            let pid = format!("{tid}-p");
            let term = format!("{tid}-term");
            tab_ids.push(tid.clone());
            tabs.push(json!({"id": tid, "workspace_id": wid, "label": format!("tab {t}"), "order": t,
                "pane_ids": [pid], "layout": {"kind": "pane", "pane_id": pid}, "revision": "1"}));
            panes.push(json!({"id": pid, "runtime_id": rt, "workspace_id": wid, "tab_id": tid, "title": null,
                "content": {"kind": "terminal", "terminal_id": term}, "revision": "1"}));
            terms.push(terminal(&term, &rt, "idle", 1));
        }
        ws.push(json!({"id": wid, "runtime_id": rt, "label": format!("project {w}"), "order": w,
            "active_tab_id": tab_ids[0], "worktree": {"repo_key": format!("repo{w}"), "repo_name": format!("repo {w}"),
            "checkout_path": format!("/Users/example/src/p{w}"), "is_linked_worktree": false}, "branch": "main", "revision": "1"}));
    }
    let snap = json!({"machine_id": mid, "revision": "1",
        "runtimes": [{"id": rt, "machine_id": mid, "backend": "herdr", "session_name": "default",
            "epoch": "e", "revision": "1", "freshness": "live", "observed_at": "x", "capabilities": ["workspace.create"]}],
        "workspaces": ws, "tabs": tabs, "panes": panes, "terminals": terms});
    CatalogState::from_snapshot(serde_json::from_value(snap).unwrap()).unwrap()
}

fn terminal(id: &str, rt: &str, status: &str, rev: u64) -> Value {
    json!({"id": id, "runtime_id": rt, "lifecycle": "live", "parent_terminal_id": null, "cwd": "/Users/example/src",
        "title": "claude", "status": {"state": status, "reason": null, "source": "backend_detected", "observed_at": "2026-01-01T00:00:00Z"},
        "agent": {"kind": "claude", "name": null, "identified_by": "backend"}, "active_conversation_id": null,
        "chat_binding": {"state": "unavailable", "revision": "0", "reason": "no_agent"},
        "write_gate": "free", "transcript_state": "unsupported", "capabilities": [], "revision": rev.to_string()})
}

fn catalog_rows(iters: u32) -> Vec<Row> {
    use yahui_client::sidebar as sb;
    let machines: Vec<yahui_client::MachineView> = (0..10).map(|m| crate::perf::machine_view(m)).collect();
    let mut views: Vec<Option<yahui_client::CatalogView>> =
        (0..10).map(|m| Some(yahui_client::CatalogView { state: catalog(m), hub: 0, stale: false, held: false })).collect();
    let prefs = sb::SidebarPrefs::default();
    let mut last = sb::project(&sb::sources_of(&machines, &views), &prefs);
    let mut k = 1u64;
    vec![run("catalog: one pane's status, 10 machines × 50 panes", iters, || {
        k += 1;
        // The patch as it arrives (client.rs: on_watch_event).
        let st = &views[3].as_ref().unwrap().state;
        let patch = json!({"machine_id": "m3", "base_revision": st.revision(), "revision": k.to_string(),
            "upserts": {"terminals": [terminal("m3-w2-t4-term", "rt-3", if k % 2 == 0 { "working" } else { "idle" }, k)]}});
        let bytes = serde_json::to_vec(&json!({"jsonrpc": "2.0", "method": "watch.event", "params": {"watch_id": "cw", "cache_epoch": "e",
            "seq": k.to_string(), "type": "catalog.patch", "data": patch}})).unwrap();
        let mut n: Value = serde_json::from_slice(&bytes).unwrap();
        let p = route(&mut n);
        let we: WatchEvent<Value> = serde_json::from_value(p).unwrap();
        let cp: CatalogPatch = serde_json::from_value(we.data).unwrap();
        let v3 = views[3].as_mut().unwrap();
        v3.state.apply_patch(&cp).unwrap();
        // CatalogEvents.next: the change's revision and staleness.
        let mut ffi_bytes = crate::perf::catalog_event(v3);
        // AppModel.flush: the changed machine's catalog (`YahuiClient.catalog`:
        // read from the shared state), then the sidebar (`SidebarModel.update`:
        // the machines' shared catalogs, borrowed).
        let c = crate::records::Catalog::of(&v3.state, 0, false);
        ffi_bytes += lowered(c);
        let now = sb::project(&sb::sources_of(&machines, &views), &prefs);
        let changes = sb::changes(&last, &now);
        last = now.clone();
        ffi_bytes += lowered(crate::sidebar::SidebarUpdate { sidebar: now.into(), changes: changes.into() });
        Pulled { ffi_bytes, items: 0, stamps: 0, page_bytes: 0 }
    })]
}

/// `CatalogEvents::next` reads the catalog once per change.
fn catalog_event(v: &yahui_client::CatalogView) -> usize {
    let cat = Some(v);
    let c = crate::records::CatalogChange {
        machine_id: "m3".into(),
        revision: cat.as_ref().map(|c| c.state.revision().to_string()),
        stale: cat.as_ref().is_none_or(|c| c.stale),
        kind: crate::records::CatalogChangeKind::Patched,
    };
    lowered(vec![c])
}

fn machine_view(m: usize) -> yahui_client::MachineView {
    yahui_client::MachineView {
        id: format!("m{m}").into(),
        label: format!("machine {m}"),
        herdr_name: None,
        name: format!("machine {m}"),
        reachable: true,
        selected_hub: None,
        route: None,
        routes: vec![],
    }
}

// --- Terminal output -------------------------------------------------------

fn terminal_rows(iters: u32) -> Vec<Row> {
    use base64::Engine as _;
    let data = base64::engine::general_purpose::STANDARD.encode(vec![b'x'; 64 * 1024]);
    let bytes = serde_json::to_vec(&json!({"jsonrpc": "2.0", "method": "terminal.view.event", "params": {
        "view_id": "v1", "sequence": "2", "source_epoch": "e", "reset": false,
        "events": [{"type": "output", "terminal_id": "term-1", "kind": "append", "data": data}]}}))
    .unwrap();
    vec![run("terminal: one 64 KiB output event, decode", iters, || {
        let mut n: Value = serde_json::from_slice(&bytes).unwrap();
        let p: yahui_protocol::terminal::TerminalViewEventParams =
            serde_json::from_value(crate::perf::terminal_params(&mut n)).unwrap();
        Pulled { ffi_bytes: 0, items: p.events.len(), stamps: 0, page_bytes: 0 }
    })]
}

/// What the hub loop does with a `terminal.view.event`'s params.
fn terminal_params(n: &mut Value) -> Value {
    route(n)
}

#[test]
#[ignore]
fn gui_data_path() {
    let mut rows = Vec::new();
    rows.extend(delta_rows(2_000, 200));
    rows.extend(delta_rows(20_000, 20));
    rows.extend(open_rows(2_000, 50));
    rows.extend(open_rows(20_000, 10));
    rows.extend(catalog_rows(200));
    rows.extend(terminal_rows(200));
    print(&rows);
}

// ---------------------------------------------------------------------------
// Regression guards: counts, not time.

/// A one-message delta in a 20,000-item conversation: one stamp crosses,
/// one item is encoded, and the FFI carries the header and one item, not
/// the conversation.
#[test]
fn a_delta_in_a_long_conversation_crosses_one_item() {
    let n = 20_000;
    let mut st = state(n);
    let mut r = Reader::new();
    let first = pull(&st, &mut r);
    assert_eq!((first.stamps, first.items), (n, n));
    let p = decode(&append_patch(&st, n, 1));
    st.apply_patch(&p).unwrap();
    r.log.patched(&p);
    let d = pull(&st, &mut r);
    assert_eq!((d.stamps, d.items), (1, 1));
    let h = lowered(fa::header(&st));
    assert!(d.ffi_bytes < h + 2_000, "{} bytes for one delta (header {h})", d.ffi_bytes);
    // The page gets the item and the small header fields, not the 2,000 turns.
    assert!(d.page_bytes < 2_000, "{} bytes into the page for one delta", d.page_bytes);
    // Nothing changed: no item crosses.
    let none = pull(&st, &mut r);
    assert_eq!((none.stamps, none.items), (0, 0));
    // A new snapshot (resync): every stamp again, no item the reader holds.
    r.log.reset();
    let again = pull(&st, &mut r);
    assert_eq!((again.stamps, again.items), (n, 0));
}

/// The log says the same as comparing every stamp: removals, re-adds and
/// new items included.
#[test]
fn item_changes_agree_with_a_full_comparison() {
    let n = 50;
    let mut st = state(n);
    let mut r = Reader::new();
    pull(&st, &mut r);
    let patches = [
        json!({"removed_items": ["i3", "i4"]}),
        json!({"items": [item(3)]}),
        json!({"items": [item(60)], "removed_items": ["i5"]}),
        json!({"removed_items": ["i60"]}),
        json!({"turns": [turn(1, 5)]}),
        json!({"removed_turns": ["t2"]}),
    ];
    for (k, extra) in patches.into_iter().enumerate() {
        let mut d = json!({"conversation_id": "conv-p", "generation": "g1", "base_revision": st.revision(),
            "revision": (2000 + k).to_string()});
        d.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let p = decode(&notification(k as u64 + 1, d));
        st.apply_patch(&p).unwrap();
        r.log.patched(&p);
        let before = r.turns.clone();
        pull(&st, &mut r);
        assert_eq!(r.turns != before, k >= 4, "turns sent again after patch {k}");
        let full: std::collections::HashMap<String, fa::ItemStamp> =
            st.item_values().map(|i| (i.id.to_string(), fa::ItemStamp::of(i))).collect();
        assert_eq!(r.known, full, "after patch {k}");
        assert_eq!(r.turns_cache.header(r.log.turns_version(), &st), fa::header(&st), "the cached turns after patch {k}");
    }
}
