//! Read-only Git changes (`git.*`, versioned `files.read`) through real
//! hubs: a machine behind the hub's bridge (as an ssh machine is), a
//! read-only device, the one-shot calls, the change notice and the
//! Changes cache of the client library, and two hubs sharing one source.
//!
//! Real: sources (fake backend; a real repository made with the installed
//! git in the test's temp dir), hubs, client library. Simulated: the
//! workspace (`workspace.create` on the fake backend with a real folder).
//! Skipped with a message when git is not installed.

mod common;

use common::*;
use serde_json::json;
use std::path::Path;
use std::process::Command;
use std::time::Duration;
use yahui_client::{ChangesEvent, FileLoad, GitWatchEvent, SideState};
use yahui_protocol::files::{FileScope, CHUNK_MAX_BYTES};
use yahui_protocol::git::{ChangeStatus, Comparison, FileVersion, Section};
use yahui_protocol::{MachineId, WorkspaceId};

fn have_git() -> bool {
    let ok = Command::new("git")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !ok {
        eprintln!("SKIPPED: git is not installed on this machine");
    }
    ok
}

fn g(dir: &Path, a: &[&str]) -> String {
    let o = Command::new("git")
        .current_dir(dir)
        .args(["-c", "commit.gpgsign=false"])
        .args(a)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.com")
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "git {a:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8_lossy(&o.stdout).trim().to_owned()
}

fn repo(d: &Path) {
    std::fs::create_dir_all(d.join("src")).unwrap();
    g(d, &["init", "-q", "-b", "main"]);
    std::fs::write(d.join("README.md"), "# hi\n").unwrap();
    std::fs::write(d.join("src/main.rs"), "fn main() {}\n").unwrap();
    let big: String = (0..60_000).map(|i| format!("{i:08}\n")).collect();
    std::fs::write(d.join("big.txt"), big).unwrap();
    g(d, &["add", "-A"]);
    g(d, &["commit", "-q", "-m", "first"]);
}

/// The workspace created on `src` for `folder`.
async fn workspace(cl: &yahui_client::Client, src: &Src, folder: &Path) -> WorkspaceId {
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
    let id = v
        .state
        .workspaces()
        .find(|w| w.label == label)
        .unwrap()
        .id
        .clone();
    id
}

const FAST_POLL: (&str, &str) = ("YAHUI_TEST_GIT_POLL_MS", "100");

#[tokio::test(flavor = "multi_thread")]
async fn changes_of_a_bridged_machine_for_a_read_device() {
    if !have_git() {
        return;
    }
    let w = World::new();
    let base = std::fs::canonicalize(w.root()).unwrap();
    let proj = base.join("proj");
    repo(&proj);
    let plain = base.join("plain");
    std::fs::create_dir_all(&plain).unwrap();

    let a = w.source("A").start();
    let b = w.source_env("B", &[FAST_POLL]).start();
    let ha = w.hub("HA", &a, &[&b]).start();
    let ctl = client(vec![ha.device("mac", "control")]);
    let ro = client(vec![ha.device("phone", "read")]);
    let mb = MachineId::from(b.machine_id());
    wait_machines(&ctl, &[a.machine_id(), b.machine_id()]).await;
    wait_machines(&ro, &[a.machine_id(), b.machine_id()]).await;
    let ws = workspace(&ctl, &b, &proj).await;
    let scope = FileScope::Workspace {
        workspace_id: ws.clone(),
    };

    // Uncommitted changes of every kind.
    let big2: String = (0..60_000).map(|i| format!("{i:08}!\n")).collect();
    std::fs::write(proj.join("big.txt"), &big2).unwrap();
    std::fs::write(proj.join("README.md"), "# hello\n").unwrap();
    g(&proj, &["add", "README.md"]);
    std::fs::write(proj.join("notes.txt"), "new\n").unwrap();

    // A read-only device reads the status, through the bridge.
    let s = ro.git_status(&mb, &scope, None, None).await.unwrap();
    assert_eq!(s.root.dir.as_deref(), proj.to_str());
    assert_eq!(s.comparison, Comparison::Uncommitted);
    assert_eq!(s.repo.branch.as_deref(), Some("main"));
    let head = g(&proj, &["rev-parse", "HEAD"]);
    assert_eq!(s.repo.head.as_deref(), Some(head.as_str()));
    let list: Vec<(Section, &str, ChangeStatus)> = s
        .files
        .iter()
        .map(|f| (f.section.clone(), f.path.as_str(), f.status.clone()))
        .collect();
    assert_eq!(
        list,
        vec![
            (Section::Staged, "README.md", ChangeStatus::Modified),
            (Section::Unstaged, "big.txt", ChangeStatus::Modified),
            (Section::Untracked, "notes.txt", ChangeStatus::Untracked),
        ]
    );
    assert_eq!(s.counts.uncommitted, 3);

    // Both sides of the big file, chunked within the frame limit.
    let f = &s.files[1];
    let mut old = String::new();
    let (mut off, mut rev) = (0u64, None::<String>);
    let old_side = f.old.as_ref().unwrap();
    loop {
        let c = ro
            .files_read_version(
                &mb,
                &scope,
                &old_side.path,
                Some(&old_side.version),
                off,
                None,
                rev.as_deref(),
            )
            .await
            .unwrap();
        assert!(c.next_offset - c.offset <= CHUNK_MAX_BYTES);
        old.push_str(c.text.as_deref().unwrap());
        rev = Some(c.revision.clone());
        off = c.next_offset;
        if c.eof {
            break;
        }
    }
    assert_eq!(old.len(), 60_000 * 9);
    let new = ro
        .read_side(&mb, &scope, f.new.as_ref().unwrap())
        .await
        .unwrap();
    assert_eq!(new.text.as_deref(), Some(big2.as_str()));

    // A unified patch; a side that does not exist.
    let p = ro
        .git_diff(&mb, &scope, "README.md", None, &Section::Staged, None)
        .await
        .unwrap();
    assert!(p.patch.contains("-# hi\n+# hello\n"), "{}", p.patch);
    let e = ro
        .files_read_version(
            &mb,
            &scope,
            "notes.txt",
            Some(&FileVersion::Head),
            0,
            None,
            None,
        )
        .await
        .unwrap_err();
    assert_eq!(e.code().as_deref(), Some("not_found"));

    // Not a repository: a defined answer.
    let pws = workspace(&ctl, &b, &plain).await;
    let e = ro
        .git_status(&mb, &FileScope::Workspace { workspace_id: pws }, None, None)
        .await
        .unwrap_err();
    assert_eq!(e.code().as_deref(), Some("not_a_repository"));

    // The change notice fires on stage and commit.
    let gw = ro.watch_git(&mb, &scope);
    let mut rx = gw.subscribe();
    let first = tokio::time::timeout(TIMEOUT, rx.recv())
        .await
        .unwrap()
        .unwrap();
    let GitWatchEvent::Changed { stamp: s0, .. } = first else {
        panic!("{first:?}")
    };
    assert_eq!(s0, s.stamp);
    g(&proj, &["add", "big.txt"]);
    let ev = tokio::time::timeout(TIMEOUT, rx.recv())
        .await
        .unwrap()
        .unwrap();
    let GitWatchEvent::Changed { stamp: s1, .. } = ev else {
        panic!("{ev:?}")
    };
    assert_ne!(s0, s1);
    g(&proj, &["commit", "-q", "-m", "second"]);
    let ev = tokio::time::timeout(TIMEOUT, rx.recv())
        .await
        .unwrap()
        .unwrap();
    let GitWatchEvent::Changed { head: h2, .. } = ev else {
        panic!("{ev:?}")
    };
    assert_eq!(h2, Some(g(&proj, &["rev-parse", "HEAD"])));
    drop(gw);

    // The Changes cache: status, an opened file, a reload after an edit.
    let ch = ro.changes(&mb, &scope);
    let mut cev = ch.subscribe();
    ch.load();
    let st = ro.wait_for(TIMEOUT, |_| ch.status()).await.unwrap();
    assert_eq!(st.files.len(), 1, "{:?}", st.files);
    assert_eq!(st.files[0].path, "notes.txt");
    std::fs::write(proj.join("src/main.rs"), "fn main() { v1() }\n").unwrap();
    let st = ro
        .wait_for(TIMEOUT, |_| {
            ch.status()
                .filter(|s| s.files.iter().any(|f| f.path == "src/main.rs"))
        })
        .await
        .expect("the watch reloaded the status");
    assert_eq!(st.counts.unstaged, 1);
    assert!(ch.open(&Section::Unstaged, "src/main.rs").is_some());
    let loaded = ro
        .wait_for(TIMEOUT, |_| {
            match ch.file(&Section::Unstaged, "src/main.rs") {
                Some(FileLoad::Loaded(d)) => Some(d),
                _ => None,
            }
        })
        .await
        .unwrap();
    let text = |s: &SideState| match s {
        SideState::Loaded(c) => c.text.clone(),
        other => panic!("{other:?}"),
    };
    assert_eq!(text(&loaded.old).as_deref(), Some("fn main() {}\n"));
    assert_eq!(text(&loaded.new).as_deref(), Some("fn main() { v1() }\n"));
    // An edit of the opened file reloads its sides.
    std::fs::write(proj.join("src/main.rs"), "fn main() { v2() }\n").unwrap();
    let reloaded = ro
        .wait_for(TIMEOUT, |_| {
            match ch.file(&Section::Unstaged, "src/main.rs") {
                Some(FileLoad::Loaded(d))
                    if text(&d.new).as_deref() == Some("fn main() { v2() }\n") =>
                {
                    Some(d)
                }
                _ => None,
            }
        })
        .await;
    assert!(reloaded.is_some(), "the opened file was not reloaded");
    let mut saw_file_event = false;
    while let Ok(e) = cev.try_recv() {
        saw_file_event |= matches!(e, ChangesEvent::FileLoaded { .. });
    }
    assert!(saw_file_event);
    // The patch through the cache, the branch comparison.
    let p = ch.patch(&Section::Unstaged, "src/main.rs").await.unwrap();
    assert!(p.patch.contains("+fn main() { v2() }"));
    ch.set_comparison(Comparison::Branch, None);
    let bs = ro
        .wait_for(TIMEOUT, |_| {
            ch.status().filter(|s| s.comparison == Comparison::Branch)
        })
        .await
        .unwrap();
    assert_eq!(bs.base.ref_name.as_deref(), Some("refs/heads/main"));
    drop(ch);

    // The machine goes offline: the hub says so.
    let mut b = b;
    b.kill();
    ro.wait_for(TIMEOUT, |c| {
        c.machine(&mb).filter(|m| !m.reachable).map(|_| ())
    })
    .await
    .unwrap();
    let e = ro.git_status(&mb, &scope, None, None).await.unwrap_err();
    assert!(
        matches!(
            e.code().as_deref(),
            Some("runtime_offline") | Some("no_route")
        ),
        "{e}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn two_hubs_read_the_same_repository() {
    if !have_git() {
        return;
    }
    let w = World::new();
    let base = std::fs::canonicalize(w.root()).unwrap();
    let proj = base.join("shared");
    repo(&proj);
    std::fs::write(proj.join("README.md"), "# changed\n").unwrap();
    let a = w.source("A").start();
    let b = w.source("B").start();
    let ha = w.hub("HA", &a, &[&b]).start();
    let hb = w.hub("HB", &b, &[]).start();
    let c1 = client(vec![ha.device("mac", "control")]);
    let c2 = client(vec![hb.device("phone", "read")]);
    let mb = MachineId::from(b.machine_id());
    wait_machines(&c1, &[a.machine_id(), b.machine_id()]).await;
    wait_machines(&c2, &[b.machine_id()]).await;
    let ws = workspace(&c1, &b, &proj).await;
    wait_catalog(&c2, &b.machine_id(), "the workspace", |v| {
        v.state.workspace(ws.as_str()).is_some()
    })
    .await;
    let scope = FileScope::Workspace { workspace_id: ws };
    let (r1, r2) = tokio::join!(
        c1.git_status(&mb, &scope, None, None),
        c2.git_status(&mb, &scope, None, None)
    );
    let (r1, r2) = (r1.unwrap(), r2.unwrap());
    assert_eq!(r1.stamp, r2.stamp);
    assert_eq!(r1.files, r2.files);
    assert_eq!(r1.root, r2.root);
    let (s1, s2) = tokio::join!(
        c1.read_side(&mb, &scope, r1.files[0].old.as_ref().unwrap()),
        c2.read_side(&mb, &scope, r2.files[0].old.as_ref().unwrap())
    );
    assert_eq!(s1.unwrap().text.as_deref(), Some("# hi\n"));
    assert_eq!(s2.unwrap().text.as_deref(), Some("# hi\n"));
}
