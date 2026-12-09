//! `yahui agent send --force` against a machine behind a hub (fake backend;
//! the agent is a `sleep` with Claude Code's per-process record): a prompt
//! refused on a screen Yahui does not recognise prints `overridable` and the
//! screen's `diagnosis`, and the same prompt with `--force` is typed.
#![cfg(target_os = "linux")]

#[path = "../../yahui-hub/tests/common/mod.rs"]
mod common;

use common::*;
use serde_json::{json, Value};
use std::process::{Command, Output};
use yahui_protocol::agent::ChatBinding;

const YAHUI: &str = env!("CARGO_BIN_EXE_yahui");

fn yahui(hubs: &std::path::Path, args: &[&str]) -> Output {
    Command::new(YAHUI).arg("--hubs").arg(hubs).args(args).output().unwrap()
}

fn lines(o: &Output) -> Vec<Value> {
    String::from_utf8_lossy(&o.stdout).lines().map(|l| serde_json::from_str(l).unwrap()).collect()
}

fn proc_start(pid: u32) -> String {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
    let rest = &stat[stat.rfind(')').unwrap() + 2..];
    rest.split_whitespace().nth(19).unwrap().to_owned()
}

#[test]
fn send_force_after_a_refusal_on_an_unknown_screen() {
    let w = World::new();
    let config = w.root().join("claude");
    std::fs::create_dir_all(config.join("sessions")).unwrap();
    std::fs::create_dir_all(config.join("projects/-w")).unwrap();
    let a = w.source("A").start();
    let b = w.source_env("B", &[("CLAUDE_CONFIG_DIR", config.to_str().unwrap())]).start();
    let ha = w.hub("HA", &a, &[&b]).start();
    let sid = "0199a0a0-0000-7000-8000-00000000abce";
    let mut agent = Command::new("sleep").arg("300").spawn().unwrap();
    let pid = agent.id();
    let domain = format!(
        "linux:{}:{}",
        std::fs::read_to_string("/etc/machine-id").unwrap().trim(),
        std::fs::read_link(format!("/proc/{pid}/ns/pid")).unwrap().display()
    );
    std::fs::write(
        config.join(format!("sessions/{pid}.json")),
        json!({"pid": pid, "sessionId": sid, "cwd": "/w", "procStart": proc_start(pid), "kind": "interactive",
               "entrypoint": "cli", "pidDomain": domain, "status": "idle"})
        .to_string(),
    )
    .unwrap();
    b.call("fake.set_terminal", json!({"session": "main", "terminal_id": "term-1", "agent": "claude", "pid": pid, "status": "idle"}));
    let rule = "─".repeat(60);
    b.call("fake.set_screen", json!({"session": "main", "terminal_id": "term-1", "text": format!("\n{rule}\n❯ \n{rule}\n  ⏸ manual mode on · ? for shortcuts\n")}));
    let conv = wait_sync("bound", || {
        b.catalog().terminals().find_map(|t| match &t.chat_binding {
            ChatBinding::Bound { conversation_id, .. } => Some(conversation_id.to_string()),
            _ => None,
        })
    });
    let hubs = w.root().join("invites.json");
    std::fs::write(&hubs, serde_json::to_string(&vec![ha.device("cli", "control")]).unwrap()).unwrap();
    let _ = yahui(&hubs, &["machines", "--wait-count", "2"]);

    // A screen no reader recognises: refused, may be sent anyway, described.
    b.call("fake.set_screen", json!({"session": "main", "terminal_id": "term-1", "text": "Something new 0.174\n\n  >> type here\n"}));
    let o = yahui(&hubs, &["agent", "send", "B", &conv, "hello"]);
    assert_eq!(o.status.code(), Some(3), "{}", String::from_utf8_lossy(&o.stderr));
    let out = lines(&o);
    let r = out.iter().find(|l| l["type"] == "receipt").unwrap_or_else(|| panic!("{out:?}"));
    assert_eq!((r["receipt"].as_str(), r["reason"].as_str()), (Some("refused"), Some("screen_unknown")), "{r}");
    assert_eq!(r["overridable"], true, "{r}");
    assert!(r["diagnosis"]["screen_shape"].as_str().is_some_and(|s| !s.is_empty()), "{r}");
    let typed = |b: &Src| b.call("fake.input_log", json!({})).as_array().unwrap().iter().filter(|e| e["terminal"] == "term-1").count();
    assert_eq!(typed(&b), 0, "nothing typed on a refusal");

    // --force: pasted and submitted.
    let o = yahui(&hubs, &["agent", "send", "B", &conv, "hello", "--force"]);
    let out = lines(&o);
    assert!(o.status.success(), "{out:?} {}", String::from_utf8_lossy(&o.stderr));
    let r = out.iter().find(|l| l["type"] == "receipt").unwrap();
    assert_eq!(r["receipt"], "delivered", "{out:?}");
    let log = b.call("fake.input_log", json!({}));
    let log: Vec<&Value> = log.as_array().unwrap().iter().filter(|e| e["terminal"] == "term-1").collect();
    assert_eq!(log.len(), 2, "{log:?}");
    assert_eq!((log[0]["kind"].as_str(), log[0]["text"].as_str()), (Some("paste"), Some("hello")), "{log:?}");
    assert_eq!((log[1]["kind"].as_str(), log[1]["key"].as_str()), (Some("key"), Some("enter")), "{log:?}");
    let _ = agent.kill();
}
