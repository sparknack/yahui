//! The Git changes API as Swift drives it: the status, a side read loop,
//! a patch, the change notice and the Changes cache, for a machine behind
//! the hub's bridge and a read-only device (a real repository made with
//! the installed git; skipped without git).

#[path = "../../yahui-hub/tests/common/mod.rs"]
mod common;

use common::{wait_hub_online, World, TIMEOUT};
use serde_json::json;
use std::path::Path;
use std::process::Command;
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

fn g(dir: &Path, a: &[&str]) {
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
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn status_sides_patch_watch_and_cache() {
    if !Command::new("git")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
    {
        eprintln!("SKIPPED: git is not installed on this machine");
        return;
    }
    let w = World::new();
    let base = std::fs::canonicalize(w.root()).unwrap();
    let proj = base.join("proj");
    std::fs::create_dir_all(proj.join("docs")).unwrap();
    g(&proj, &["init", "-q", "-b", "main"]);
    std::fs::write(proj.join("docs/a.md"), "# a\n").unwrap();
    let body = "x\n".repeat(300 * 1024);
    std::fs::write(proj.join("big.txt"), &body).unwrap();
    g(&proj, &["add", "-A"]);
    g(&proj, &["commit", "-q", "-m", "first"]);
    std::fs::write(proj.join("docs/a.md"), "# a, changed\n").unwrap();
    std::fs::write(proj.join("big.txt"), "short now\n").unwrap();
    let a = w.source("A").start();
    let b = w
        .source_env("B", &[("YAHUI_TEST_GIT_POLL_MS", "100")])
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

    let s = c
        .clone()
        .git_status(bm.clone(), scope.clone(), None, None)
        .await
        .unwrap();
    assert_eq!(s.comparison, "uncommitted");
    assert_eq!(s.repo.branch.as_deref(), Some("main"));
    let paths: Vec<(&str, &str)> = s
        .files
        .iter()
        .map(|f| (f.section.as_str(), f.path.as_str()))
        .collect();
    assert_eq!(
        paths,
        vec![("unstaged", "big.txt"), ("unstaged", "docs/a.md")]
    );
    assert_eq!(s.counts.unstaged, 2);

    // The read loop Swift runs for the old side (three chunks).
    let old = s.files[0].old.clone().unwrap();
    assert_eq!(old.version, FileVersionRecord::Index);
    let (mut off, mut rev, mut text, mut chunks) = (0u64, None::<String>, String::new(), 0);
    loop {
        let ch = c
            .clone()
            .files_read_version(
                bm.clone(),
                scope.clone(),
                old.path.clone(),
                Some(old.version.clone()),
                off,
                None,
                rev.clone(),
            )
            .await
            .unwrap();
        assert_eq!(ch.version, Some(FileVersionRecord::Index));
        text.push_str(ch.text.as_deref().unwrap());
        rev = Some(ch.revision);
        off = ch.next_offset;
        chunks += 1;
        if ch.eof {
            break;
        }
    }
    assert_eq!((text.len(), chunks), (body.len(), 3));
    let head = c
        .clone()
        .git_read_side(
            bm.clone(),
            scope.clone(),
            GitSideRecord {
                version: FileVersionRecord::Head,
                path: "docs/a.md".into(),
            },
        )
        .await
        .unwrap();
    assert_eq!(head.text.as_deref(), Some("# a\n"));
    assert!(head.commit.is_some());
    match c
        .clone()
        .files_read_version(
            bm.clone(),
            scope.clone(),
            "nope.md".into(),
            Some(FileVersionRecord::Head),
            0,
            None,
            None,
        )
        .await
    {
        Err(FfiError::Refused { code, .. }) => assert_eq!(code, "not_found"),
        other => panic!("{other:?}"),
    }
    let p = c
        .clone()
        .git_diff(
            bm.clone(),
            scope.clone(),
            "docs/a.md".into(),
            None,
            "unstaged".into(),
            None,
        )
        .await
        .unwrap();
    assert!(p.patch.contains("+# a, changed"), "{}", p.patch);

    // The change notice.
    let gw = c.watch_git(bm.clone(), scope.clone());
    let first = tokio::time::timeout(TIMEOUT, gw.clone().next())
        .await
        .unwrap()
        .unwrap();
    assert!(
        matches!(&first, GitWatchEventRecord::Changed { stamp, .. } if *stamp == s.stamp),
        "{first:?}"
    );
    std::fs::write(proj.join("new.txt"), "n\n").unwrap();
    let ev = tokio::time::timeout(TIMEOUT, gw.clone().next())
        .await
        .unwrap()
        .unwrap();
    assert!(
        matches!(&ev, GitWatchEventRecord::Changed { stamp, .. } if *stamp != s.stamp),
        "{ev:?}"
    );
    gw.close();
    assert!(gw.clone().next().await.is_none());

    // The Changes cache: load, prefetch, an opened file's two sides.
    let ch = c.changes(bm.clone(), scope.clone());
    ch.load();
    let ev = tokio::time::timeout(TIMEOUT, ch.clone().next())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(ev, ChangesEventRecord::Loaded);
    let st = ch.status().unwrap();
    assert_eq!(st.files.len(), 3);
    assert_eq!(st.counts.untracked, 1);
    ch.prefetch(2);
    let d = until("docs/a.md loaded", || {
        match ch.file("unstaged".into(), "docs/a.md".into()) {
            Some(FileLoadRecord::Loaded { diff }) => Some(diff),
            _ => None,
        }
    })
    .await;
    match (&d.old, &d.new) {
        (SideStateRecord::Loaded { content: o }, SideStateRecord::Loaded { content: n }) => {
            assert_eq!(o.text.as_deref(), Some("# a\n"));
            assert_eq!(n.text.as_deref(), Some("# a, changed\n"));
        }
        other => panic!("{other:?}"),
    }
    assert!(ch.open("untracked".into(), "new.txt".into()).is_some());
    let d = until("new.txt loaded", || {
        match ch.file("untracked".into(), "new.txt".into()) {
            Some(FileLoadRecord::Loaded { diff }) => Some(diff),
            _ => None,
        }
    })
    .await;
    assert_eq!(d.old, SideStateRecord::Absent);
    let p = ch
        .clone()
        .patch("unstaged".into(), "docs/a.md".into())
        .await
        .unwrap();
    assert!(p.patch.contains("+# a, changed"));
    ch.set_comparison("branch".into(), None);
    let bs = until("the branch comparison", || {
        ch.status().filter(|s| s.comparison == "branch")
    })
    .await;
    assert_eq!(bs.base.ref_name.as_deref(), Some("refs/heads/main"));
    assert_eq!(bs.counts.branch, Some(3));

    // No longer a repository: the watch ends and the status says why; back, `load()` again.
    std::fs::rename(proj.join(".git"), proj.join(".git-off")).unwrap();
    let failed = tokio::time::timeout(TIMEOUT, async {
        loop {
            match ch.clone().next().await {
                Some(ChangesEventRecord::Failed { code, .. }) => return code,
                Some(_) => continue,
                None => return String::new(),
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(failed, "not_a_repository");
    std::fs::rename(proj.join(".git-off"), proj.join(".git")).unwrap();
    ch.load();
    let back = tokio::time::timeout(TIMEOUT, async {
        loop {
            match ch.clone().next().await {
                Some(ChangesEventRecord::Loaded) => return true,
                Some(_) => continue,
                None => return false,
            }
        }
    })
    .await
    .unwrap();
    assert!(back);
    ch.close();
    assert!(ch.clone().next().await.is_none());
}
