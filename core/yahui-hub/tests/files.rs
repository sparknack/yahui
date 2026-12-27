//! Read-only file browsing (`files.*`) through real hubs: a machine behind
//! the hub's bridge (as an ssh machine is), a read-only and a control
//! device, the tree cache and change notices of the client library, two
//! hubs sharing one source, and a machine that goes offline.
//!
//! Real: sources (fake backend; real files in the test's temp dir), hubs,
//! client library. Simulated: the workspaces (`workspace.create` on the
//! fake backend with a real folder).

mod common;

use common::*;
use serde_json::json;
use std::path::Path;
use std::time::Duration;
use yahui_client::{FileWatchEvent, TreeEvent};
use yahui_protocol::files::{Children, FileScope, CHUNK_MAX_BYTES};
use yahui_protocol::{MachineId, TerminalId, WorkspaceId};

fn tree(root: &Path) {
    std::fs::create_dir_all(root.join("src/inner")).unwrap();
    std::fs::write(root.join("README.md"), "# hi\n").unwrap();
    std::fs::write(root.join("src/main.rs"), "fn main() {}\n").unwrap();
    std::fs::write(root.join("src/inner/deep.rs"), "// deep\n").unwrap();
    let big: String = (0..60_000).map(|i| format!("{i:08}\n")).collect();
    std::fs::write(root.join("big.txt"), big).unwrap();
}

/// The workspace created on `src` for `folder` and its first terminal.
async fn workspace(
    cl: &yahui_client::Client,
    src: &Src,
    folder: &Path,
) -> (WorkspaceId, TerminalId) {
    src.apply(
        "workspace.create",
        json!({"folder": folder.to_str().unwrap()}),
    );
    let label = folder.file_name().unwrap().to_str().unwrap().to_owned();
    let m = MachineId::from(src.machine_id());
    cl.watch_catalog(&m);
    let v = wait_catalog(cl, &src.machine_id(), "the workspace", |v| {
        ws_label(&v.state, &label)
    })
    .await;
    let ws = v
        .state
        .workspaces()
        .find(|w| w.label == label)
        .unwrap()
        .id
        .clone();
    let term = v
        .state
        .terminals()
        .find(|t| t.cwd.as_deref() == folder.to_str())
        .unwrap()
        .id
        .clone();
    (ws, term)
}

const FAST_POLL: (&str, &str) = ("YAHUI_TEST_FILES_POLL_MS", "100");

#[tokio::test(flavor = "multi_thread")]
async fn files_of_a_bridged_machine_for_read_and_control_devices() {
    let w = World::new();
    let base = std::fs::canonicalize(w.root()).unwrap();
    let proj = base.join("proj");
    let outside = base.join("elsewhere");
    tree(&proj);
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("out.log"), "log line\n").unwrap();

    let a = w.source("A").start();
    let b = w.source_env("B", &[FAST_POLL]).start();
    let ha = w.hub("HA", &a, &[&b]).start();
    let ctl = client(vec![ha.device("mac", "control")]);
    let ro = client(vec![ha.device("phone", "read")]);
    let mb = MachineId::from(b.machine_id());
    wait_machines(&ctl, &[a.machine_id(), b.machine_id()]).await;
    wait_machines(&ro, &[a.machine_id(), b.machine_id()]).await;
    let (ws, term) = workspace(&ctl, &b, &proj).await;
    let scope = FileScope::Workspace {
        workspace_id: ws.clone(),
    };

    // A deep listing: root, src, src/inner in one answer.
    let r = ro.files_list(&mb, &scope, "", None, None).await.unwrap();
    assert_eq!(r.root.dir.as_deref(), proj.to_str());
    let paths: Vec<&str> = r.dirs.iter().map(|d| d.path.as_str()).collect();
    assert_eq!(paths, vec!["", "src", "src/inner"]);
    let names: Vec<&str> = r.dirs[0].entries.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, vec!["src", "big.txt", "README.md"]);
    assert_eq!(r.dirs[0].entries[0].children, Some(Children::Loaded));

    // A big file in chunks through the bridge (every answer within the
    // frame limit).
    let mut text = String::new();
    let (mut off, mut rev) = (0u64, None::<String>);
    loop {
        let c = ro
            .files_read(&mb, &scope, "big.txt", off, None, rev.as_deref())
            .await
            .unwrap();
        assert!(c.next_offset - c.offset <= CHUNK_MAX_BYTES);
        text.push_str(c.text.as_deref().unwrap());
        rev = Some(c.revision.clone());
        off = c.next_offset;
        if c.eof {
            break;
        }
    }
    assert_eq!(text.len(), 60_000 * 9);

    // Traversal is refused whatever the device.
    let e = ctl
        .files_read(&mb, &scope, "../elsewhere/out.log", 0, None, None)
        .await
        .unwrap_err();
    assert_eq!(e.code().as_deref(), Some("outside_root"));

    // A link in a message of the terminal: relative to its cwd, with a line.
    let r = ro
        .files_resolve(&mb, "src/main.rs:1:4", Some(&ws), Some(&term), None)
        .await
        .unwrap();
    assert_eq!(
        (r.path.as_str(), r.line, r.column),
        ("src/main.rs", Some(1), Some(4))
    );
    assert_eq!(r.scope, scope);
    // An absolute path outside every workspace: control devices only (the
    // terminal gives them the same reach).
    let link = FileScope::Link {
        terminal_id: Some(term.clone()),
        conversation_id: None,
    };
    let log = outside.join("out.log");
    let r = ctl
        .files_resolve(&mb, log.to_str().unwrap(), Some(&ws), Some(&term), None)
        .await
        .unwrap();
    assert_eq!(r.scope, link);
    let c = ctl
        .files_read(&mb, &link, &r.path, 0, None, None)
        .await
        .unwrap();
    assert_eq!(c.text.as_deref(), Some("log line\n"));
    let e = ro
        .files_read(&mb, &link, log.to_str().unwrap(), 0, None, None)
        .await
        .unwrap_err();
    assert_eq!(e.code().as_deref(), Some("forbidden"));
    let e = ro
        .files_resolve(&mb, log.to_str().unwrap(), None, Some(&term), None)
        .await
        .unwrap_err();
    assert_eq!(e.code().as_deref(), Some("forbidden"));
    // The paths of a message: those that exist within the device's reach.
    let ctx = yahui_client::PathContext {
        machine: mb.clone(),
        workspace: Some(ws.clone()),
        terminal: Some(term.clone()),
        conversation: None,
    };
    let paths: Vec<String> = vec![
        "src/main.rs:1:4".into(),
        log.to_str().unwrap().into(),
        "src/nope.rs".into(),
    ];
    let names = |v: Vec<yahui_protocol::files::CheckedLink>| {
        v.into_iter().map(|f| f.link).collect::<Vec<_>>()
    };
    assert_eq!(names(ro.check_paths(&ctx, &paths).await), ["src/main.rs:1:4"]);
    assert_eq!(
        names(ctl.check_paths(&ctx, &paths).await),
        ["src/main.rs:1:4", log.to_str().unwrap()]
    );

    // The change notice of an open file.
    let fw = ro.watch_file(&mb, &scope, "README.md");
    let mut rx = fw.subscribe();
    let first = tokio::time::timeout(TIMEOUT, rx.recv())
        .await
        .unwrap()
        .unwrap();
    let FileWatchEvent::Changed { stat: Some(s0), .. } = first else {
        panic!("{first:?}")
    };
    std::fs::write(proj.join("README.md"), "# hello again\n").unwrap();
    let ev = tokio::time::timeout(TIMEOUT, rx.recv())
        .await
        .unwrap()
        .unwrap();
    let FileWatchEvent::Changed { stat: Some(s1), .. } = ev else {
        panic!("{ev:?}")
    };
    assert_ne!(s0.revision, s1.revision);
    assert_eq!(s1.size, 14);
    drop(fw);

    // The tree cache: the root loads at once, an expand answers from the
    // cache and prefetches, a new file in an expanded directory reloads it.
    let t = ro.file_tree(&mb, &scope);
    let mut tev = t.subscribe();
    assert!(t.expand("").is_none(), "nothing known yet");
    let loaded = ro.wait_for(TIMEOUT, |_| t.dir("src/inner")).await;
    assert!(loaded.is_some(), "prefetched two levels below the root");
    let known = t.expand("src").expect("known before the answer");
    assert_eq!(known.entries.len(), 2);
    std::fs::write(proj.join("src/new.rs"), "").unwrap();
    let deadline = tokio::time::Instant::now() + TIMEOUT;
    loop {
        if t.dir("src")
            .is_some_and(|d| d.entries.iter().any(|e| e.name == "new.rs"))
        {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "src was not reloaded"
        );
        let _ = tokio::time::timeout(Duration::from_millis(200), tev.recv()).await;
    }
    drop(t);

    // The workspace's directory removed: root_gone.
    std::fs::rename(&proj, base.join("proj-moved")).unwrap();
    let e = ro
        .files_list(&mb, &scope, "", Some(1), None)
        .await
        .unwrap_err();
    assert_eq!(e.code().as_deref(), Some("root_gone"));
    let t = ro.file_tree(&mb, &scope);
    let mut tev = t.subscribe();
    t.expand("");
    let ev = tokio::time::timeout(TIMEOUT, tev.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(
        matches!(&ev, TreeEvent::Failed { code, .. } if code == "root_gone"),
        "{ev:?}"
    );
    std::fs::rename(base.join("proj-moved"), &proj).unwrap();

    // The machine goes offline: the hub says so.
    let mut b = b;
    b.kill();
    let gone = ro
        .wait_for(TIMEOUT, |c| {
            c.machine(&mb).filter(|m| !m.reachable).map(|_| ())
        })
        .await;
    assert!(gone.is_some());
    let e = ro
        .files_list(&mb, &scope, "", Some(1), None)
        .await
        .unwrap_err();
    assert!(
        matches!(
            e.code().as_deref(),
            Some("runtime_offline") | Some("no_route")
        ),
        "{e}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn two_hubs_read_the_same_source() {
    let w = World::new();
    let base = std::fs::canonicalize(w.root()).unwrap();
    let proj = base.join("shared");
    tree(&proj);
    let a = w.source("A").start();
    let b = w.source("B").start();
    let ha = w.hub("HA", &a, &[&b]).start();
    let hb = w.hub("HB", &b, &[]).start();
    let c1 = client(vec![ha.device("mac", "control")]);
    let c2 = client(vec![hb.device("phone", "read")]);
    let mb = MachineId::from(b.machine_id());
    wait_machines(&c1, &[a.machine_id(), b.machine_id()]).await;
    wait_machines(&c2, &[b.machine_id()]).await;
    let (ws, _) = workspace(&c1, &b, &proj).await;
    wait_catalog(&c2, &b.machine_id(), "the workspace", |v| {
        v.state.workspace(ws.as_str()).is_some()
    })
    .await;
    let scope = FileScope::Workspace { workspace_id: ws };
    let (r1, r2) = tokio::join!(
        c1.files_read(&mb, &scope, "src/main.rs", 0, None, None),
        c2.files_read(&mb, &scope, "src/main.rs", 0, None, None)
    );
    let (r1, r2) = (r1.unwrap(), r2.unwrap());
    assert_eq!(r1.text, r2.text);
    assert_eq!(r1.revision, r2.revision);
    assert_eq!(r1.root, r2.root);
}
