//! The files API as Swift drives it: one-shot calls, a chunked read loop
//! (progress = next_offset / size), a file's change notice and the tree
//! cache, for a machine behind the hub's bridge.

#[path = "../../yahui-hub/tests/common/mod.rs"]
mod common;

use common::{wait_hub_online, World, TIMEOUT};
use serde_json::json;
use std::time::{Duration, Instant};
use yahui_ffi::*;

async fn until<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn list_read_watch_and_tree() {
    let w = World::new();
    let base = std::fs::canonicalize(w.root()).unwrap();
    let proj = base.join("proj");
    std::fs::create_dir_all(proj.join("docs")).unwrap();
    std::fs::write(proj.join("docs/a.md"), "# a\n").unwrap();
    let body = "x".repeat(600 * 1024);
    std::fs::write(proj.join("big.txt"), &body).unwrap();
    std::fs::write(proj.join("bin.dat"), b"\0\x01\x02").unwrap();
    let a = w.source("A").start();
    let b = w
        .source_env("B", &[("YAHUI_TEST_FILES_POLL_MS", "100")])
        .start();
    let ha = w.hub("HA", &a, &[&b]).start();
    let bm = b.machine_id();
    wait_hub_online(&ha, &[a.machine_id(), bm.clone()]).await;
    b.apply(
        "workspace.create",
        json!({"folder": proj.to_str().unwrap()}),
    );
    // The source publishes it on its next refresh.
    let t0 = std::time::Instant::now();
    while !b.catalog().workspaces().any(|w| w.label == "proj") {
        assert!(
            t0.elapsed() < std::time::Duration::from_secs(20),
            "the workspace never appeared"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    let invite = serde_json::to_string(&ha.device("phone", "read")).unwrap();
    let c = YahuiClient::new(
        invite,
        ClientConfig {
            connect_timeout_ms: 3000,
            ..ClientConfig::default()
        },
    )
    .unwrap();
    c.wait_discovery().await.unwrap();
    c.watch_catalog(bm.clone()).unwrap();
    let ws = until("the workspace", || {
        c.catalog(bm.clone())?
            .workspaces
            .into_iter()
            .find(|w| w.label == "proj")
            .map(|w| w.id)
    })
    .await;
    let scope = FileScopeRecord::Workspace {
        workspace_id: ws.clone(),
    };

    let l = c
        .clone()
        .files_list(bm.clone(), scope.clone(), String::new(), Some(2), None)
        .await
        .unwrap();
    assert_eq!(l.root.scope, scope);
    assert_eq!(l.dirs.len(), 2);
    assert_eq!(l.dirs[0].entries[0].name, "docs");
    assert_eq!(l.dirs[0].entries[0].children.as_deref(), Some("loaded"));

    // The read loop Swift runs.
    let (mut off, mut rev, mut text, mut chunks) = (0u64, None::<String>, String::new(), 0);
    loop {
        let ch = c
            .clone()
            .files_read(
                bm.clone(),
                scope.clone(),
                "big.txt".into(),
                off,
                None,
                rev.clone(),
            )
            .await
            .unwrap();
        assert_eq!(ch.kind, "text");
        text.push_str(ch.text.as_deref().unwrap());
        rev = Some(ch.revision);
        off = ch.next_offset;
        chunks += 1;
        if ch.eof {
            break;
        }
    }
    assert_eq!((text.len(), chunks), (body.len(), 3));
    match c
        .clone()
        .files_read(bm.clone(), scope.clone(), "bin.dat".into(), 0, None, None)
        .await
    {
        Err(FfiError::Refused { code, .. }) => assert_eq!(code, "binary"),
        other => panic!("{other:?}"),
    }
    let st = c
        .clone()
        .files_stat(bm.clone(), scope.clone(), "docs/a.md".into(), None)
        .await
        .unwrap();
    assert_eq!((st.stat.kind.as_str(), st.stat.size), ("file", 4));
    let r = c
        .clone()
        .files_resolve(
            bm.clone(),
            "docs/a.md#L3".into(),
            Some(ws.clone()),
            None,
            None,
        )
        .await
        .unwrap();
    assert_eq!((r.path.as_str(), r.line), ("docs/a.md", Some(3)));

    // A file's change notice.
    let fw = c.watch_file(bm.clone(), scope.clone(), "docs/a.md".into());
    let first = tokio::time::timeout(TIMEOUT, fw.clone().next())
        .await
        .unwrap()
        .unwrap();
    assert!(
        matches!(first, FileWatchEventRecord::Changed { stat: Some(_), .. }),
        "{first:?}"
    );
    std::fs::write(proj.join("docs/a.md"), "# changed\n").unwrap();
    let ev = tokio::time::timeout(TIMEOUT, fw.clone().next())
        .await
        .unwrap()
        .unwrap();
    assert!(
        matches!(&ev, FileWatchEventRecord::Changed { stat: Some(s), .. } if s.size == 10),
        "{ev:?}"
    );
    fw.close();
    assert!(fw.clone().next().await.is_none());

    // The tree cache.
    let t = c.file_tree(bm.clone(), scope.clone());
    assert!(t.expand(String::new()).is_none());
    let ev = tokio::time::timeout(TIMEOUT, t.clone().next())
        .await
        .unwrap()
        .unwrap();
    assert!(
        matches!(&ev, FileTreeEventRecord::Loaded { paths } if paths.contains(&"docs".to_owned())),
        "{ev:?}"
    );
    let docs = t.expand("docs".into()).expect("prefetched");
    assert_eq!(docs.entries[0].name, "a.md");
    assert_eq!(t.root().unwrap().dir.as_deref(), proj.to_str());
    t.close();
    assert!(t.clone().next().await.is_none());
}
