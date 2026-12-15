//! `yahui files ls|stat|cat|resolve|stream` against a machine behind a hub.

#[path = "../../yahui-hub/tests/common/mod.rs"]
mod common;

use common::*;
use serde_json::{json, Value};
use std::process::{Command, Output};

const YAHUI: &str = env!("CARGO_BIN_EXE_yahui");

fn yahui(hubs: &std::path::Path, args: &[&str]) -> Output {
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

#[test]
fn files_ls_stat_cat_and_resolve() {
    let w = World::new();
    let base = std::fs::canonicalize(w.root()).unwrap();
    let proj = base.join("proj");
    std::fs::create_dir_all(proj.join("src")).unwrap();
    std::fs::write(proj.join("src/lib.rs"), "pub fn f() {}\n").unwrap();
    let body: String = (0..50_000).map(|i| format!("{i}\n")).collect();
    std::fs::write(proj.join("log.txt"), &body).unwrap();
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

    let ls = ok_json(yahui(
        &hubs,
        &["files", "ls", "B", "--workspace", "proj", "--depth", "2"],
    ));
    assert_eq!(ls["root"]["dir"], proj.to_str().unwrap());
    assert_eq!(ls["dirs"][0]["entries"][0]["name"], "src");
    assert_eq!(ls["dirs"][1]["path"], "src");
    let st = ok_json(yahui(
        &hubs,
        &["files", "stat", "B", "--workspace", "proj", "src/lib.rs"],
    ));
    assert_eq!(
        (st["kind"].as_str(), st["size"].as_u64()),
        (Some("file"), Some(14))
    );
    // cat reads every chunk with the first chunk's revision.
    let out = ok(&yahui(
        &hubs,
        &["files", "cat", "B", "--workspace", "proj", "log.txt"],
    ));
    assert_eq!(out, body);
    let chunks = ok(&yahui(
        &hubs,
        &[
            "files",
            "cat",
            "B",
            "--workspace",
            "proj",
            "log.txt",
            "--json",
        ],
    ));
    assert!(chunks.lines().count() >= 2);
    let r = ok_json(yahui(
        &hubs,
        &[
            "files",
            "resolve",
            "B",
            "src/lib.rs:1:5",
            "--workspace",
            "proj",
        ],
    ));
    assert_eq!(
        (r["path"].as_str(), r["line"].as_u64(), r["column"].as_u64()),
        (Some("src/lib.rs"), Some(1), Some(5))
    );
    // Errors carry the reason code.
    let o = yahui(&hubs, &["files", "cat", "B", "--workspace", "proj", "../x"]);
    assert!(!o.status.success());
    assert!(
        String::from_utf8_lossy(&o.stderr).contains("outside_root"),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
}

/// A video: an MP4 file type box, then bytes that repeat nowhere.
fn video(len: usize) -> Vec<u8> {
    let mut v = b"\0\0\0\x18ftypisom\0\0\x02\0isomiso2".to_vec();
    let mut x: u32 = 0x2545_f491;
    while v.len() < len {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        v.push(x as u8);
    }
    v
}

#[test]
fn files_stream_writes_a_range() {
    let w = World::new();
    let proj = std::fs::canonicalize(w.root()).unwrap().join("proj");
    std::fs::create_dir_all(&proj).unwrap();
    let body = video(700 * 1024);
    std::fs::write(proj.join("a.mp4"), &body).unwrap();
    let a = w.source("A").start();
    let b = w.source("B").start();
    let ha = w.hub("HA", &a, &[&b]).start();
    b.apply("workspace.create", json!({"folder": proj.to_str().unwrap()}));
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

    let range = |extra: &[&str]| {
        let mut args = vec!["files", "stream", "B", "--workspace", "proj", "a.mp4"];
        args.extend_from_slice(extra);
        let o = yahui(&hubs, &args);
        assert!(
            o.status.success(),
            "yahui failed ({}): {}",
            o.status,
            String::from_utf8_lossy(&o.stderr)
        );
        o.stdout
    };
    // A range across several frames and the client's pipe; the rest to
    // the end.
    assert!(range(&["--offset", "1000", "--length", "300000"]) == body[1000..301_000]);
    assert!(range(&["--offset", "500000"]) == body[500_000..]);
    // A text file is not media.
    std::fs::write(proj.join("n.txt"), "notes\n").unwrap();
    let o = yahui(&hubs, &["files", "stream", "B", "--workspace", "proj", "n.txt"]);
    assert!(!o.status.success());
    assert!(
        String::from_utf8_lossy(&o.stderr).contains("not_media"),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
}
