//! `yahui git status|diff|show-side` against a machine behind a hub (a
//! real repository made with the installed git; skipped without git).

#[path = "../../yahui-hub/tests/common/mod.rs"]
mod common;

use common::*;
use serde_json::{json, Value};
use std::path::Path;
use std::process::{Command, Output};

const YAHUI: &str = env!("CARGO_BIN_EXE_yahui");

fn yahui(hubs: &Path, args: &[&str]) -> Output {
    Command::new(YAHUI)
        .arg("--hubs")
        .arg(hubs)
        .args(args)
        .output()
        .unwrap()
}

fn ok(o: &Output) -> String {
    assert!(
        o.status.success(),
        "yahui failed ({}): {}",
        o.status,
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8(o.stdout.clone()).unwrap()
}

fn ok_json(o: Output) -> Value {
    serde_json::from_str(ok(&o).lines().next().expect("one JSON line")).unwrap()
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

#[test]
fn git_status_diff_and_show_side() {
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
    std::fs::create_dir_all(proj.join("src")).unwrap();
    g(&proj, &["init", "-q", "-b", "main"]);
    let body: String = (0..50_000).map(|i| format!("{i}\n")).collect();
    std::fs::write(proj.join("log.txt"), &body).unwrap();
    std::fs::write(proj.join("src/lib.rs"), "pub fn f() {}\n").unwrap();
    g(&proj, &["add", "-A"]);
    g(&proj, &["commit", "-q", "-m", "first"]);
    std::fs::write(proj.join("src/lib.rs"), "pub fn g() {}\n").unwrap();
    let a = w.source("A").start();
    let b = w.source("B").start();
    let ha = w.hub("HA", &a, &[&b]).start();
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
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let hubs = w.root().join("invites.json");
    std::fs::write(
        &hubs,
        serde_json::to_string(&vec![ha.device("cli", "read")]).unwrap(),
    )
    .unwrap();
    let _ = yahui(&hubs, &["machines", "--wait-count", "2"]);

    let st = ok_json(yahui(&hubs, &["git", "status", "B", "--workspace", "proj"]));
    assert_eq!(st["root"]["dir"], proj.to_str().unwrap());
    assert_eq!(st["comparison"], "uncommitted");
    assert_eq!(st["repo"]["branch"], "main");
    assert_eq!(st["files"][0]["path"], "src/lib.rs");
    assert_eq!(st["files"][0]["section"], "unstaged");
    assert_eq!(st["counts"]["uncommitted"], 1);
    let br = ok_json(yahui(
        &hubs,
        &["git", "status", "B", "--workspace", "proj", "--branch"],
    ));
    assert_eq!(br["comparison"], "branch");
    assert_eq!(br["base"]["ref"], "refs/heads/main");

    let patch = ok(&yahui(
        &hubs,
        &[
            "git",
            "diff",
            "B",
            "--workspace",
            "proj",
            "src/lib.rs",
            "--section",
            "unstaged",
        ],
    ));
    assert!(
        patch.contains("-pub fn f() {}\n+pub fn g() {}\n"),
        "{patch}"
    );
    // show-side reads every chunk of a Git version.
    let out = ok(&yahui(
        &hubs,
        &[
            "git",
            "show-side",
            "B",
            "--workspace",
            "proj",
            "log.txt",
            "--version",
            "head",
        ],
    ));
    assert_eq!(out, body);
    let old = ok(&yahui(
        &hubs,
        &[
            "git",
            "show-side",
            "B",
            "--workspace",
            "proj",
            "src/lib.rs",
            "--version",
            "index",
        ],
    ));
    assert_eq!(old, "pub fn f() {}\n");
    // Errors carry the reason code.
    let o = yahui(
        &hubs,
        &[
            "git",
            "show-side",
            "B",
            "--workspace",
            "proj",
            "nope.rs",
            "--version",
            "head",
        ],
    );
    assert!(!o.status.success());
    assert!(
        String::from_utf8_lossy(&o.stderr).contains("not_found"),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
}
