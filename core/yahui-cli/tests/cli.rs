//! Drives the `yahui` binary as a script would: machines, catalog --wait,
//! cmd, worktrees. Sources and hubs come from the yahui-hub test harness.

#[path = "../../yahui-hub/tests/common/mod.rs"]
mod common;

use common::*;
use serde_json::Value;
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

fn ok_json(o: Output) -> Value {
    assert!(
        o.status.success(),
        "yahui failed ({}): {}",
        o.status,
        String::from_utf8_lossy(&o.stderr)
    );
    let text = String::from_utf8(o.stdout).unwrap();
    serde_json::from_str(text.lines().next().expect("one JSON line")).unwrap()
}

#[test]
fn machines_catalog_wait_cmd_and_worktrees() {
    let w = World::new();
    let a = w.source("A").start();
    let b = w.source("B").start();
    let ha = w.hub("HA", &a, &[&b]).start();
    let hubs = w.root().join("invites.json");
    std::fs::write(
        &hubs,
        format!(
            "{}\n",
            serde_json::to_string(&ha.device("cli", "control")).unwrap()
        ),
    )
    .unwrap();
    let readonly = w.root().join("read.json");
    std::fs::write(
        &readonly,
        serde_json::to_string(&vec![ha.device("ro", "read")]).unwrap(),
    )
    .unwrap();

    let ms = ok_json(yahui(&hubs, &["machines", "--wait-count", "2"]));
    let mut labels: Vec<&str> = ms
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["label"].as_str().unwrap())
        .collect();
    labels.sort();
    assert_eq!(labels, vec!["A", "B"]);

    // catalog by label, with a named wait condition.
    let snap = ok_json(yahui(&hubs, &["catalog", "B", "--wait-workspace", "Beta"]));
    assert_eq!(snap["machine_id"], b.machine_id());
    let beta = snap["workspaces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["label"] == "Beta")
        .unwrap()
        .clone();

    // cmd prints the final record.
    let input = format!(
        r#"{{"workspace_id": "{}", "label": "Gamma"}}"#,
        beta["id"].as_str().unwrap()
    );
    let rec = ok_json(yahui(
        &hubs,
        &[
            "cmd",
            &b.machine_id(),
            "workspace.rename",
            "--input",
            &input,
            "--runtime",
            "main",
        ],
    ));
    assert_eq!(rec["state"], "submitted", "{rec}");
    assert_eq!(rec["kind"], "workspace.rename");

    // A simple predicate wait sees the result.
    let snap = ok_json(yahui(
        &hubs,
        &["catalog", "B", "--wait", "workspaces.label=Gamma"],
    ));
    assert!(snap["workspaces"]
        .as_array()
        .unwrap()
        .iter()
        .any(|w| w["label"] == "Gamma"));

    // worktrees of the workspace with a repository.
    let repo_ws = snap["workspaces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|w| !w["worktree"].is_null())
        .unwrap()
        .clone();
    let wt = ok_json(yahui(
        &hubs,
        &["worktrees", "B", repo_ws["id"].as_str().unwrap()],
    ));
    assert_eq!(wt["worktrees"].as_array().unwrap().len(), 3, "{wt}");
    // Every field is printed: flags, and the fake's own dirtiness; the
    // commit time is unknown (the fake's paths are not on disk): null.
    let rows = wt["worktrees"].as_array().unwrap();
    assert_eq!(rows[0]["is_main"], true, "{wt}");
    assert_eq!(rows[0]["is_linked"], false, "{wt}");
    assert_eq!(rows[1]["is_linked"], true, "{wt}");
    assert_eq!(rows[1]["dirty"], false, "{wt}");
    assert_eq!(rows[2]["dirty"], true, "{wt}");
    assert_eq!(rows[2]["changes"], 1, "{wt}");
    for r in rows {
        for k in ["detached", "bare", "prunable"] {
            assert_eq!(r[k], false, "{k}: {wt}");
        }
        assert!(r["last_commit_at"].is_null(), "{wt}");
    }

    // A wait that never holds times out with status 1.
    let o = yahui(
        &hubs,
        &[
            "catalog",
            "B",
            "--wait-workspace",
            "never",
            "--timeout",
            "1",
        ],
    );
    assert_eq!(o.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&o.stderr).contains("timed out"));

    // A read device is refused.
    let o = yahui(
        &readonly,
        &[
            "cmd",
            "B",
            "workspace.rename",
            "--input",
            &input,
            "--runtime",
            "main",
        ],
    );
    assert_eq!(o.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&o.stderr).contains("forbidden"),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
}

/// Reads JSON lines from a running `yahui … --watch` until `f` accepts one.
fn read_until(
    lines: &mut impl Iterator<Item = std::io::Result<String>>,
    what: &str,
    f: impl Fn(&Value) -> bool,
) -> Value {
    for l in lines {
        let v: Value = serde_json::from_str(&l.unwrap()).unwrap();
        if f(&v) {
            return v;
        }
    }
    panic!("the watch ended without {what}");
}

#[test]
fn machines_watch_and_catalog_watch_full() {
    use std::io::{BufRead, BufReader};
    use std::process::Stdio;
    let w = World::new();
    let a = w.source("A").start();
    let mut b = w.source("B").start();
    let ha = w.hub("HA", &a, &[&b]).start();
    let hubs = w.root().join("invites.json");
    std::fs::write(
        &hubs,
        serde_json::to_string(&ha.device("cli", "control")).unwrap(),
    )
    .unwrap();

    // machines --watch: the first line is the list, then typed lines on change.
    let mut child = Command::new(YAHUI)
        .arg("--hubs")
        .arg(&hubs)
        .args([
            "--timeout",
            "20",
            "machines",
            "--wait-count",
            "2",
            "--watch",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let first: Value = serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
    assert_eq!(first.as_array().unwrap().len(), 2, "{first}");
    b.kill();
    let down = read_until(&mut lines, "B unreachable", |v| {
        v["type"] == "machines"
            && v["machines"]
                .as_array()
                .unwrap()
                .iter()
                .any(|m| m["label"] == "B" && m["reachable"] == false)
    });
    // B stays listed; the line has a timestamp.
    assert!(down["at_ms"].is_u64(), "{down}");
    assert_eq!(down["machines"].as_array().unwrap().len(), 2, "{down}");
    b.restart();
    read_until(&mut lines, "B reachable again", |v| {
        v["type"] == "machines"
            && v["machines"]
                .as_array()
                .unwrap()
                .iter()
                .all(|m| m["reachable"] == true)
    });
    let _ = child.kill();
    let _ = child.wait();

    // catalog --watch --full: every patched line carries the whole catalog.
    let mut child = Command::new(YAHUI)
        .arg("--hubs")
        .arg(&hubs)
        .args([
            "--timeout",
            "20",
            "catalog",
            "B",
            "--wait-workspace",
            "Beta",
            "--watch",
            "--full",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let snap: Value = serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
    let beta = snap["workspaces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["label"] == "Beta")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let rec = ok_json(yahui(
        &hubs,
        &[
            "cmd",
            "B",
            "workspace.rename",
            "--input",
            &format!(r#"{{"workspace_id": "{beta}", "label": "Delta"}}"#),
            "--runtime",
            "main",
        ],
    ));
    assert_eq!(rec["state"], "submitted", "{rec}");
    let patched = read_until(&mut lines, "a patch with Delta", |v| {
        v["type"] == "patched"
            && v["snapshot"]["workspaces"]
                .as_array()
                .is_some_and(|ws| ws.iter().any(|w| w["label"] == "Delta"))
    });
    assert!(patched["revision"].is_string(), "{patched}");
    assert!(patched["at_ms"].is_u64(), "{patched}");
    let _ = child.kill();
    let _ = child.wait();

    // --epoch sends another runtime_epoch precondition: an old one is stale.
    let o = yahui(
        &hubs,
        &[
            "cmd",
            "B",
            "workspace.rename",
            "--input",
            &format!(r#"{{"workspace_id": "{beta}", "label": "Epsilon"}}"#),
            "--runtime",
            "main",
            "--epoch",
            "an-earlier-epoch",
        ],
    );
    assert_eq!(o.status.code(), Some(3));
    let rec: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(rec["state"], "failed", "{rec}");
    assert_eq!(rec["error"]["code"], "target_stale", "{rec}");

    // --full needs --watch.
    let o = yahui(&hubs, &["catalog", "B", "--full"]);
    assert_eq!(o.status.code(), Some(2));
}

/// Every node of a printed sidebar, in pre-order.
fn sidebar_nodes(s: &Value) -> Vec<Value> {
    fn go(n: &Value, out: &mut Vec<Value>) {
        out.push(n.clone());
        for c in n["children"].as_array().unwrap() {
            go(c, out);
        }
    }
    let mut out = Vec::new();
    for part in ["shared_projects", "machines", "agents"] {
        for n in s[part].as_array().unwrap() {
            go(n, &mut out);
        }
    }
    out
}

#[test]
fn sidebar_projects_every_workspace_once_and_watch_reports_changes() {
    use std::io::{BufRead, BufReader};
    use std::process::Stdio;
    let w = World::new();
    let a = w.source("A").start();
    let b = w.source("B").start();
    let ha = w.hub("HA", &a, &[&b]).start();
    let hubs = w.root().join("invites.json");
    std::fs::write(
        &hubs,
        serde_json::to_string(&ha.device("cli", "control")).unwrap(),
    )
    .unwrap();
    let ok = ok_json(yahui(&hubs, &["machines", "--wait-count", "2"]));
    assert_eq!(ok.as_array().unwrap().len(), 2);

    let out = ok_json(yahui(
        &hubs,
        &[
            "sidebar",
            "--order",
            &format!("{},{}", b.machine_id(), a.machine_id()),
        ],
    ));
    assert_eq!(out["complete"], true, "{out}");
    let s = &out["sidebar"];
    let nodes = sidebar_nodes(s);
    // Each machine's workspaces appear exactly once, under that machine.
    for src in [&a, &b] {
        let cat = src.catalog();
        for ws in cat.workspaces() {
            let hits: Vec<&Value> = nodes
                .iter()
                .filter(|n| n["workspace_id"] == ws.id.as_str())
                .collect();
            assert_eq!(hits.len(), 1, "{}: {hits:?}", ws.id);
            assert_eq!(hits[0]["machine_id"], src.machine_id());
            assert_eq!(hits[0]["title"], ws.label.as_str());
        }
    }
    // A and B run the same fake world: every project is shared, and the
    // machine order inside a project follows --order.
    let shared = s["shared_projects"].as_array().unwrap();
    assert!(!shared.is_empty());
    for p in shared {
        let ms: Vec<&str> = p["children"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["machine_id"].as_str().unwrap())
            .collect();
        assert_eq!(ms, [b.machine_id(), a.machine_id()], "{p}");
    }
    let machines: Vec<&str> = s["machines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        machines,
        [
            format!("machine:{}", b.machine_id()),
            format!("machine:{}", a.machine_id())
        ]
    );
    // Agents are listed with their terminal ids.
    for n in s["agents"].as_array().unwrap() {
        assert_eq!(n["kind"], "agent");
        assert!(n["terminal_id"].is_string());
    }

    // --watch: a rename on A splits its project from B's.
    let mut child = Command::new(YAHUI)
        .arg("--hubs")
        .arg(&hubs)
        .args(["--timeout", "20", "sidebar", "--watch"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let first: Value = serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
    assert_eq!(first["complete"], true);
    let beta = a
        .catalog()
        .workspaces()
        .find(|w| w.label == "Beta")
        .unwrap()
        .id
        .clone();
    // (The fake applies commands by native id: Beta is ws-2.)
    a.apply(
        "workspace.rename",
        serde_json::json!({"workspace_id": "ws-2", "label": "Solo"}),
    );
    let l = read_until(&mut lines, "the rename", |l| {
        l["type"] == "sidebar"
            && sidebar_nodes(&l["sidebar"])
                .iter()
                .any(|n| n["workspace_id"] == beta.as_str() && n["title"] == "Solo")
    });
    let changed = &l["changes"];
    assert!(
        changed["changed"]
            .as_array()
            .unwrap()
            .iter()
            .chain(changed["added"].as_array().unwrap())
            .any(|id| id == &Value::from(format!("workspace:{beta}"))),
        "{changed}"
    );
    // "Solo" lives under machine A only now.
    let m = l["sidebar"]["machines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["machine_id"] == a.machine_id())
        .unwrap();
    assert!(m["children"]
        .as_array()
        .unwrap()
        .iter()
        .any(|n| n["workspace_id"] == beta.as_str()));
    let _ = child.kill();
    let _ = child.wait();
}
