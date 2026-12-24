use super::*;
use crate::mutes::tests::Machine;
use serde_json::json;

fn rec(r: &str, w: &str, hue: u16) -> Record {
    Record { runtime_id: RuntimeId::from(r), workspace_id: WorkspaceId::from(w), hue }
}

/// `n` workspaces `w00`, `w01`, … of runtime `r`, in their order.
fn living(r: &'static str, n: usize) -> Vec<(&'static str, &'static str, i64)> {
    const IDS: [&str; 16] =
        ["w00", "w01", "w02", "w03", "w04", "w05", "w06", "w07", "w08", "w09", "w10", "w11", "w12", "w13", "w14", "w15"];
    (0..n).map(|i| (r, IDS[i], i as i64)).collect()
}

#[test]
fn new_workspaces_take_the_least_used_hue_farthest_from_the_one_before() {
    let mut h = Hues::default();
    assert!(h.assign(living("rt-1", 12)));
    let hues: Vec<u16> = h.workspaces.iter().map(|r| r.hue).collect();
    // Every hue once; each differs from the one before by half the circle or nearly.
    assert_eq!(hues, [5, 185, 35, 215, 65, 245, 95, 275, 125, 305, 155, 335]);
    assert!(!h.assign(living("rt-1", 12)), "a kept hue is never chosen again");
    // All used once: the farthest from the last (335) of them all.
    assert!(h.assign(living("rt-1", 13)));
    assert_eq!(h.hue("rt-1", "w12"), Some(155));
    // Another runtime counts on its own.
    assert!(h.assign(living("rt-2", 1)));
    assert_eq!(h.hue("rt-2", "w00"), Some(5));
}

#[test]
fn a_gone_workspace_s_hue_is_free_again() {
    let mut h = Hues::default();
    h.workspaces = vec![rec("rt-1", "a", 5), rec("rt-1", "b", 185), rec("rt-1", "gone", 35)];
    // `gone` is not published (not pruned yet): 35 counts as unused, and is
    // as far from 185 (the last living one) as 335 is; the first in the
    // order wins.
    assert!(h.assign([("rt-1", "a", 0), ("rt-1", "b", 1), ("rt-1", "c", 2)]));
    assert_eq!(h.hue("rt-1", "c"), Some(35));
}

#[test]
fn pruning_drops_the_hues_of_workspaces_that_are_gone() {
    let mut h = Hues::default();
    h.workspaces = vec![rec("rt-1", "ws-1", 15), rec("rt-1", "ws-gone", 45), rec("rt-2", "ws-1", 75), rec("rt-gone", "ws-1", 105)];
    let rts: HashMap<&str, Listed> = HashMap::from([
        ("rt-1", Some(HashSet::from(["ws-1"]))),
        // Stale: keeps everything.
        ("rt-2", None),
    ]);
    assert!(!h.prune(None), "nothing before the runtimes are listed");
    assert!(h.prune(Some(&rts)));
    assert_eq!(h.workspaces, vec![rec("rt-1", "ws-1", 15), rec("rt-2", "ws-1", 75)]);
    assert!(!h.prune(Some(&rts)), "again: nothing to drop");
}

#[test]
fn the_store_keeps_hues_across_a_reopen() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join(FILE_NAME);
    let s = HuesStore::open(Some(path.clone()));
    let kept = s.update_with(|h| h.assign(living("rt-1", 3)));
    s.flush().unwrap();
    assert_eq!(HuesStore::open(Some(path)).records(), kept);
    assert_eq!(kept.workspaces.len(), 3);
}

// ---------------------------------------------------------------------------
// A source over the fake backend

fn hue(m: &Machine, native: &str) -> Option<u16> {
    let w = m.engine.deriver().workspace_id(&m.runtime("main").0, native);
    m.published().workspace(w.as_str()).unwrap().hue
}

/// Every published workspace has its hue from the first catalog on; the
/// hues outlive a restart of the source; a new workspace gets one unlike
/// the one made before it; a closed one's hue goes with it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_workspace_keeps_its_hue_over_a_restart_and_loses_it_when_closed() {
    let state = tempfile::tempdir().unwrap();
    let (fb, before) = {
        let m = Machine::open(state.path()).await;
        let snap = m.published();
        assert!(snap.workspaces().all(|w| w.hue.is_some_and(|h| PALETTE.contains(&h))), "every workspace has its hue");
        let before: Vec<_> = snap.workspaces().map(|w| (w.id.clone(), w.hue)).collect();
        m.source.hues.flush().unwrap();
        (m.fb.clone(), before)
    };
    let file: Hues = serde_json::from_slice(&std::fs::read(state.path().join(FILE_NAME)).unwrap()).unwrap();
    assert_eq!(file.workspaces.len(), before.len());

    let m = Machine::open_with(state.path(), fb).await;
    let after: Vec<_> = m.published().workspaces().map(|w| (w.id.clone(), w.hue)).collect();
    assert_eq!(after, before, "the same hues after a restart");

    // The main runtime's two workspaces in their order, then a new one: not
    // a used hue, and the farthest from the one before it (185) that is
    // first in the order.
    assert_eq!((hue(&m, "ws-1"), hue(&m, "ws-2")), (Some(5), Some(185)));
    let r = m.external("workspace.create", json!({"folder": "/tmp/x"})).await;
    let native = r["workspace_id"].as_str().unwrap_or_else(|| panic!("{r}")).to_owned();
    assert_eq!(hue(&m, &native), Some(35));

    m.external("workspace.close", json!({"workspace_id": "ws-2", "terminals": "end"})).await;
    let gone = m.engine.deriver().workspace_id(&m.runtime("main").0, "ws-2");
    assert!(m.source.hues.records().hue(m.runtime("main").0.as_str(), gone.as_str()).is_none(), "the hue went with the workspace");
}
