use super::*;
use crate::mutes::tests::Machine;
use crate::records::Records;
use serde_json::{json, Value};

fn rec(r: &str, w: &str, at_ms: u64) -> Record {
    Record { runtime_id: RuntimeId::from(r), workspace_id: WorkspaceId::from(w), at_ms }
}

#[test]
fn a_kept_time_moves_at_most_once_a_minute() {
    let mut s = Shown::default();
    assert!(s.apply(&rec("rt-1", "ws-1", 1_000_000)));
    assert!(!s.apply(&rec("rt-1", "ws-1", 1_000_000 + 59_999)), "within the minute: nothing changes");
    assert!(!s.apply(&rec("rt-1", "ws-1", 999_000)), "an earlier time: nothing changes");
    assert!(s.apply(&rec("rt-1", "ws-1", 1_060_000)), "a minute later: the new time");
    assert!(s.apply(&rec("rt-1", "ws-2", 1_000_100)), "another workspace has its own time");
    assert_eq!(s.at("rt-1", "ws-1").map(|r| r.at_ms), Some(1_060_000));
    assert_eq!(s.workspaces.len(), 2);
    assert_eq!(rec("rt-1", "ws-1", 1_764_579_900_000).rfc3339(), "2025-12-01T09:05:00.000Z");
}

#[test]
fn pruning_drops_the_times_of_workspaces_that_are_gone() {
    let mut s = Shown::default();
    for r in [rec("rt-1", "ws-1", 1), rec("rt-1", "ws-gone", 1), rec("rt-2", "ws-1", 1), rec("rt-gone", "ws-1", 1)] {
        assert!(s.apply(&r));
    }
    let rts: HashMap<&str, Listed> = HashMap::from([
        ("rt-1", Some(HashSet::from(["ws-1"]))),
        // Stale: keeps everything.
        ("rt-2", None),
    ]);
    assert!(!s.prune(None), "nothing before the runtimes are listed");
    assert!(s.prune(Some(&rts)));
    assert_eq!(s.workspaces, vec![rec("rt-1", "ws-1", 1), rec("rt-2", "ws-1", 1)]);
    assert!(!s.prune(Some(&rts)), "again: nothing to drop");
}

#[test]
fn the_store_keeps_times_across_a_reopen() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join(FILE_NAME);
    let s = ShownStore::open(Some(path.clone()));
    assert!(s.set(&rec("rt-1", "ws-1", 5)).unwrap());
    assert!(!s.set(&rec("rt-1", "ws-1", 6)).unwrap(), "within the minute: not written again");
    assert_eq!(ShownStore::open(Some(path)).records(), s.records());
    assert_eq!(s.records().len(), 1);
}

// ---------------------------------------------------------------------------
// A source over the fake backend

fn ws(m: &Machine, native: &str) -> WorkspaceId {
    m.engine.deriver().workspace_id(&m.runtime("main").0, native)
}

fn params(m: &Machine, native: &str) -> Value {
    json!({"machine_id": "m_t", "runtime_id": m.runtime("main").0, "workspace_id": ws(m, native)})
}

fn shown_at(m: &Machine, native: &str) -> Option<String> {
    m.published().workspace(ws(m, native).as_str()).unwrap().shown_at.clone()
}

/// `workspace.shown` from a device with read permission (what showing a
/// workspace needs); the reply.
async fn show(m: &mut Machine, native: &str) -> Value {
    let p = params(m, native);
    m.wire.call_as("read", "workspace.shown", p).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_runtime_lists_workspace_shown() {
    let state = tempfile::tempdir().unwrap();
    let m = Machine::open(state.path()).await;
    for r in &m.engine.snapshot().runtimes {
        assert!(r.capabilities.iter().any(|c| c == SHOWN_CAPABILITY), "{}: {:?}", r.session_name, r.capabilities);
    }
}

/// A read device shows a workspace: the time is kept, written to the file
/// and published once; shown again within the minute, nothing is
/// published; the other workspace has none.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_shown_workspace_is_published_once_and_not_again_within_the_minute() {
    let state = tempfile::tempdir().unwrap();
    let mut m = Machine::open(state.path()).await;
    assert_eq!(shown_at(&m, "ws-1"), None);
    let w = m.watch().await;
    let r = show(&mut m, "ws-1").await;
    assert_eq!(r["result"], json!({}), "{r}");
    let ev = m.wire.event(&w).await;
    let up = &ev["params"]["data"]["upserts"]["workspaces"];
    assert_eq!(up.as_array().map(Vec::len), Some(1), "{ev}");
    assert_eq!(up[0]["id"], ws(&m, "ws-1").as_str());
    let at = up[0]["shown_at"].as_str().unwrap_or_else(|| panic!("{ev}")).to_owned();
    assert_eq!(shown_at(&m, "ws-1").as_deref(), Some(at.as_str()));
    assert_eq!(shown_at(&m, "ws-2"), None);
    let file: Shown = serde_json::from_slice(&std::fs::read(state.path().join(FILE_NAME)).unwrap()).unwrap();
    assert_eq!(file.workspaces.len(), 1);

    show(&mut m, "ws-1").await;
    m.wire.quiet(&w).await;
    assert_eq!(shown_at(&m, "ws-1").as_deref(), Some(at.as_str()));
}

/// The time outlives a restart of the source; it goes when its workspace
/// is closed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_shown_time_survives_a_restart_and_goes_with_its_workspace() {
    let state = tempfile::tempdir().unwrap();
    let (fb, at) = {
        let mut m = Machine::open(state.path()).await;
        show(&mut m, "ws-2").await;
        (m.fb.clone(), shown_at(&m, "ws-2").expect("published"))
    };
    let m = Machine::open_with(state.path(), fb).await;
    assert_eq!(shown_at(&m, "ws-2").as_deref(), Some(at.as_str()), "from its first catalog on");
    m.external("workspace.close", json!({"workspace_id": "ws-2", "terminals": "end"})).await;
    assert!(m.published().workspace(ws(&m, "ws-2").as_str()).is_none());
    assert!(m.source.shown.records().workspaces.is_empty(), "the time went with the workspace");
}

/// Refused with the neighbouring workspace reads' reasons: a workspace or
/// runtime the current catalog does not have, a stale runtime.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn workspace_shown_is_refused_with_its_reason() {
    let state = tempfile::tempdir().unwrap();
    let mut m = Machine::open(state.path()).await;
    let code = |r: &Value| r["error"]["data"]["code"].as_str().unwrap_or_default().to_owned();
    let mut p = params(&m, "ws-1");
    p["workspace_id"] = json!("ws_unknown");
    assert_eq!(code(&m.wire.call_as("read", "workspace.shown", p.clone()).await), "target_stale");
    p = params(&m, "ws-1");
    p["runtime_id"] = json!("rt_unknown");
    assert_eq!(code(&m.wire.call_as("read", "workspace.shown", p).await), "target_stale");
    m.control("fake.liveness", json!({"session": "main", "state": "stale"})).await;
    let p = params(&m, "ws-1");
    assert_eq!(code(&m.wire.call_as("control", "workspace.shown", p).await), "runtime_offline");
    assert!(m.source.shown.records().workspaces.is_empty());
}
