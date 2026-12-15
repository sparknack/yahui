//! `files` and `git` through the relay (the other two new protocols,
//! `forward` and `attachment`, have their relay tests in forward.rs and
//! attachments.rs): a phone that reaches the machine's own hub only
//! through the relay lists, reads and watches files and reads changes.

mod common;
#[path = "support/testhub.rs"]
mod testhub;

use common::*;
use serde_json::json;
use std::path::Path;
use std::process::Command;
use std::time::Duration;
use yahui_client::FileWatchEvent;
use yahui_protocol::files::FileScope;
use yahui_protocol::git::{ChangeStatus, Section};
use yahui_protocol::MachineId;

/// The machine `src` behind an in-process hub on a test relay, and a
/// control device that reaches that hub only through the relay. The relay
/// is returned to keep it running.
async fn relayed(
    src: &Src,
) -> (
    testhub::TestHub,
    yahui_relay::server::TestRelay,
    yahui_client::Client,
) {
    use yahui_relay::server::TestRelay;
    let token = yahui_relay::new_token();
    let relay = TestRelay::start(
        "127.0.0.1:0".parse().unwrap(),
        vec![yahui_relay::token_sha256(&token)],
    )
    .await
    .unwrap();
    let bridge = src.bridge();
    let label = src.name.clone();
    let h = testhub::TestHub::start_with(move |cfg| {
        cfg.providers = vec![std::sync::Arc::new(yahui_hub::discovery::LocalProvider {
            label,
            herdr_name: None,
            bridge,
        })];
        cfg.poll_interval = Duration::from_millis(200);
    })
    .await;
    h.listen(true).await;
    let rid = yahui_relay::new_relay_id();
    h.call(
        "hub.set_relay",
        json!({"url": relay.url(), "token": token, "relay_id": rid}),
    )
    .await
    .unwrap();
    let deadline = std::time::Instant::now() + TIMEOUT;
    while h.call("hub.status", json!({})).await.unwrap()["relay"]["state"] != "connected" {
        assert!(std::time::Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let (_, t) = h.start_pairing("control", None).await;
    let inv = yahui_client::pair(&t, "Phone", "iPhone", &testhub::opts())
        .await
        .unwrap();
    let only_relay = yahui_client::Invite {
        addresses: vec![],
        ..inv
    };
    let mut o = fast_options();
    o.connect.relay_delay = Duration::from_millis(50);
    let cl = yahui_client::Client::start(vec![only_relay], o);
    wait_machines(&cl, &[src.machine_id()]).await;
    assert!(cl.hub_connection(0).unwrap().is_relayed());
    (h, relay, cl)
}

/// Creates the workspace for `folder` on `src`; its id once the client has it.
async fn workspace(cl: &yahui_client::Client, src: &Src, folder: &Path) -> FileScope {
    src.apply(
        "workspace.create",
        json!({"folder": folder.to_str().unwrap()}),
    );
    let label = folder.file_name().unwrap().to_str().unwrap().to_owned();
    cl.watch_catalog(&MachineId::from(src.machine_id()));
    let v = wait_catalog(cl, &src.machine_id(), "the workspace", |v| {
        ws_label(&v.state, &label)
    })
    .await;
    let workspace_id = v
        .state
        .workspaces()
        .find(|w| w.label == label)
        .unwrap()
        .id
        .clone();
    FileScope::Workspace { workspace_id }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn files_through_the_relay() {
    let w = World::new();
    let proj = std::fs::canonicalize(w.root()).unwrap().join("proj");
    std::fs::create_dir_all(proj.join("src")).unwrap();
    std::fs::write(proj.join("src/main.rs"), "fn main() {}\n").unwrap();
    // Several chunks, through 64 KiB relay messages.
    let big: String = (0..60_000).map(|i| format!("{i:08}\n")).collect();
    std::fs::write(proj.join("big.txt"), &big).unwrap();
    let src = w
        .source_env("R", &[("YAHUI_TEST_FILES_POLL_MS", "100")])
        .start();
    let (_h, relay, cl) = relayed(&src).await;
    let m = MachineId::from(src.machine_id());
    let scope = workspace(&cl, &src, &proj).await;

    let l = cl.files_list(&m, &scope, "", Some(2), None).await.unwrap();
    let paths: Vec<&str> = l.dirs.iter().map(|d| d.path.as_str()).collect();
    assert_eq!(paths, vec!["", "src"]);
    let (mut text, mut off, mut rev) = (String::new(), 0u64, None::<String>);
    loop {
        let c = cl
            .files_read(&m, &scope, "big.txt", off, None, rev.as_deref())
            .await
            .unwrap();
        text.push_str(c.text.as_deref().unwrap());
        rev = Some(c.revision.clone());
        off = c.next_offset;
        if c.eof {
            break;
        }
    }
    assert_eq!(text, big);

    // A change notice reaches the phone through the relay.
    let fw = cl.watch_file(&m, &scope, "src/main.rs");
    let mut rx = fw.subscribe();
    let first = tokio::time::timeout(TIMEOUT, rx.recv())
        .await
        .unwrap()
        .unwrap();
    let FileWatchEvent::Changed { stat: Some(s0), .. } = first else {
        panic!("{first:?}")
    };
    std::fs::write(proj.join("src/main.rs"), "fn main() { f() }\n").unwrap();
    let ev = tokio::time::timeout(TIMEOUT, rx.recv())
        .await
        .expect("a change notice through the relay")
        .unwrap();
    let FileWatchEvent::Changed { stat: Some(s1), .. } = ev else {
        panic!("{ev:?}")
    };
    assert_ne!(s0.revision, s1.revision);
    assert!(relay.seen().frames.len() > 2);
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
    assert!(
        o.status.success(),
        "git {a:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn changes_through_the_relay() {
    if !Command::new("git")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
    {
        eprintln!("SKIPPED: git is not installed on this machine");
        return;
    }
    let w = World::new();
    let proj = std::fs::canonicalize(w.root()).unwrap().join("repo");
    std::fs::create_dir_all(&proj).unwrap();
    g(&proj, &["init", "-q", "-b", "main"]);
    std::fs::write(proj.join("README.md"), "# hi\n").unwrap();
    g(&proj, &["add", "-A"]);
    g(&proj, &["commit", "-q", "-m", "first"]);
    std::fs::write(proj.join("README.md"), "# hello\n").unwrap();
    std::fs::write(proj.join("notes.txt"), "new\n").unwrap();
    let src = w
        .source_env("R", &[("YAHUI_TEST_GIT_POLL_MS", "100")])
        .start();
    let (_h, _relay, cl) = relayed(&src).await;
    let m = MachineId::from(src.machine_id());
    let scope = workspace(&cl, &src, &proj).await;

    let s = cl.git_status(&m, &scope, None, None).await.unwrap();
    let list: Vec<(Section, &str, ChangeStatus)> = s
        .files
        .iter()
        .map(|f| (f.section.clone(), f.path.as_str(), f.status.clone()))
        .collect();
    assert_eq!(
        list,
        vec![
            (Section::Unstaged, "README.md", ChangeStatus::Modified),
            (Section::Untracked, "notes.txt", ChangeStatus::Untracked),
        ]
    );
    let d = cl
        .git_diff(&m, &scope, "README.md", None, &Section::Unstaged, None)
        .await
        .unwrap();
    let patch = serde_json::to_string(&d).unwrap();
    assert!(patch.contains("hello"), "{patch}");
    // Both sides of the file, read through the relay.
    let new = cl
        .read_side(&m, &scope, s.files[0].new.as_ref().unwrap())
        .await
        .unwrap();
    assert_eq!(new.text.as_deref(), Some("# hello\n"));
}
