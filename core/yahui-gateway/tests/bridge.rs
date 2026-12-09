//! The bridge: auto-start, watches through stdio pipes, several connections.

mod common;

use common::*;
use serde_json::{json, Value};
use std::os::unix::fs::PermissionsExt;
use yahui_protocol::catalog::WatchEventData;

fn mode(p: &std::path::Path) -> u32 {
    std::fs::metadata(p).unwrap().permissions().mode() & 0o777
}

/// The native ID of the fake's tab labelled `label` in `session`.
fn native_tab(c: &mut Client, session: &str, label: &str) -> String {
    let w = c.ok("fake.world", json!({}));
    for ws in w["sessions"][session]["workspaces"].as_array().unwrap() {
        for t in ws["tabs"].as_array().unwrap() {
            if t["label"] == label {
                return t["id"].as_str().unwrap().to_owned();
            }
        }
    }
    panic!("no tab {label}");
}

#[test]
fn bridge_autostarts_daemon_and_streams_patches() {
    let env = Env::new();
    assert!(!env.socket.exists());
    let mut c = env.bridge();
    let machine = hello_machine(&mut c);

    // The daemon it started is private and detached.
    assert!(env.socket.exists());
    assert_eq!(mode(&env.socket), 0o600);
    assert_eq!(mode(env.socket.parent().unwrap()), 0o700);
    assert_eq!(mode(&env.state), 0o700);
    assert_eq!(mode(&env.cache), 0o700);
    for f in ["machine_id", "id_key", "lock", "source.log"] {
        assert_eq!(mode(&env.state.join(f)), 0o600, "{f}");
    }
    let pid = env.daemon_pid().unwrap();
    assert!(alive(pid));

    let mut m = Mirror::watch(&mut c, &machine);
    assert_eq!(m.state.runtimes().count(), 2);
    assert!(m.state.workspaces().count() >= 3);

    // Another client changes the backend: a patch arrives.
    let tab = native_tab(&mut c, "main", "edit");
    c.ok(
        "fake.apply",
        json!({"session": "main", "kind": "tab.rename", "input": {"tab_id": tab, "label": "edited"}}),
    );
    let before = m.state.revision().clone();
    let p = m.next_patch(&mut c);
    assert_eq!(p.base_revision, before);
    assert_eq!(p.revision.to_u64(), Some(before.to_u64().unwrap() + 1));
    assert_eq!(p.upserts.tabs.len(), 1);
    assert_eq!(p.upserts.tabs[0].label, "edited");
    assert!(p.upserts.workspaces.is_empty() && p.upserts.panes.is_empty() && p.deletes.is_empty());
    m.assert_matches_get(&mut c);

    // A burst of external changes is coalesced and still converges.
    for i in 0..20 {
        c.ok(
            "fake.set_terminal",
            json!({"session": "main", "terminal_id": "term-1", "title": format!("t{i}")}),
        );
    }
    m.until(&mut c, |s| {
        s.terminals().any(|t| t.title.as_deref() == Some("t19"))
    });
    m.assert_matches_get(&mut c);

    // Closing the bridge does not stop the daemon.
    drop(c);
    let mut c2 = env.bridge();
    assert_eq!(hello_machine(&mut c2), machine);
    assert_eq!(env.daemon_pid(), Some(pid));
    assert!(alive(pid));
}

#[test]
fn concurrent_bridges_share_state_and_a_slow_watcher_is_closed() {
    // A small watch queue so that a non-reading watcher overflows quickly.
    let env = Env::new()
        .arg("--watch-queue-bytes")
        .arg("200000")
        .arg("--refresh-interval-ms")
        .arg("1");
    let mut a = env.bridge();
    let machine = hello_machine(&mut a);
    let mut b = env.bridge();
    assert_eq!(hello_machine(&mut b), machine);
    let mut ma = Mirror::watch(&mut a, &machine);
    let mut mb = Mirror::watch(&mut b, &machine);
    assert_eq!(ma.state, mb.state, "identical snapshots and revisions");

    // Both see the same patch.
    let tab = native_tab(&mut a, "main", "edit");
    a.ok(
        "fake.apply",
        json!({"session": "main", "kind": "tab.rename", "input": {"tab_id": tab, "label": "both"}}),
    );
    let pa = ma.next_patch(&mut a);
    let pb = mb.next_patch(&mut b);
    assert_eq!(pa, pb);
    assert_eq!(ma.state, mb.state);

    // B stops reading; A keeps going with large patches.
    b.pause_reading();
    let big = "x".repeat(32 * 1024);
    let rounds = 150;
    for i in 0..rounds {
        a.ok(
            "fake.set_terminal",
            json!({"session": "main", "terminal_id": "term-1", "title": format!("{i}{big}")}),
        );
        let want = format!("{i}{big}");
        ma.until(&mut a, |s| {
            s.terminals()
                .any(|t| t.title.as_deref() == Some(want.as_str()))
        });
    }
    ma.assert_matches_get(&mut a);

    b.resume_reading();
    // B now reads: contiguous patches, then watch.closed(resync_required),
    // and nothing is silently skipped before it.
    let mut patches = 0;
    loop {
        let ev = b.watch_event(&mb.watch_id);
        let seq = ev.seq.to_u64().unwrap();
        assert_eq!(seq, mb.seq + 1, "no gap before the close");
        mb.seq = seq;
        match ev.typed().unwrap() {
            WatchEventData::CatalogPatch(p) => {
                mb.state.apply_patch(&p).unwrap();
                patches += 1;
            }
            WatchEventData::WatchClosed(c) => {
                assert_eq!(c.reason, "resync_required");
                break;
            }
            other => panic!("unexpected {other:?}"),
        }
    }
    assert!(
        patches < rounds,
        "the slow watcher must have overflowed ({patches})"
    );
    // Nothing follows the close on that watch.
    assert!(b
        .try_notification_where(std::time::Duration::from_millis(200), |n| {
            n["params"]["watch_id"] == Value::String(mb.watch_id.clone())
        })
        .is_none());
    // B's connection still works and can resync.
    let mut mb2 = Mirror::watch(&mut b, &machine);
    assert_eq!(mb2.state.revision(), ma.state.revision());
    mb2.assert_matches_get(&mut b);
    // A was unaffected throughout and still receives patches.
    a.ok(
        "fake.set_terminal",
        json!({"session": "main", "terminal_id": "term-1", "title": "end"}),
    );
    ma.until(&mut a, |s| {
        s.terminals().any(|t| t.title.as_deref() == Some("end"))
    });
    mb2.until(&mut b, |s| {
        s.terminals().any(|t| t.title.as_deref() == Some("end"))
    });
    assert_eq!(ma.state, mb2.state);

    // watch.close ends a watch; closing an unknown one reports false.
    assert_eq!(
        b.ok("watch.close", json!({"watch_id": mb2.watch_id}))["closed"],
        true
    );
    assert_eq!(
        b.ok("watch.close", json!({"watch_id": "w999"}))["closed"],
        false
    );
}
