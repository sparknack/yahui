//! `yahui agent attach` and `yahui agent send --attach` against a machine
//! behind a hub (fake backend; the agent is a `sleep` with Claude Code's
//! per-process record).

#[path = "../../yahui-hub/tests/common/mod.rs"]
mod common;

use common::*;
use serde_json::{json, Value};
use std::process::{Command, Output};
use yahui_protocol::agent::ChatBinding;

const YAHUI: &str = env!("CARGO_BIN_EXE_yahui");

fn yahui(hubs: &std::path::Path, args: &[&str]) -> Output {
    Command::new(YAHUI)
        .arg("--hubs")
        .arg(hubs)
        .args(args)
        .output()
        .unwrap()
}

fn lines(o: &Output) -> Vec<Value> {
    assert!(
        o.status.success(),
        "yahui failed ({}): {}",
        o.status,
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8_lossy(&o.stdout)
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

fn proc_start(pid: u32) -> String {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
    let rest = &stat[stat.rfind(')').unwrap() + 2..];
    rest.split_whitespace().nth(19).unwrap().to_owned()
}

#[test]
#[cfg(target_os = "linux")]
fn attach_and_send_with_attachments() {
    let w = World::new();
    let config = w.root().join("claude");
    std::fs::create_dir_all(config.join("sessions")).unwrap();
    std::fs::create_dir_all(config.join("projects/-w")).unwrap();
    let a = w.source("A").start();
    let b = w
        .source_env("B", &[("CLAUDE_CONFIG_DIR", config.to_str().unwrap())])
        .start();
    let ha = w.hub("HA", &a, &[&b]).start();
    let sid = "0199a0a0-0000-7000-8000-00000000abcd";
    let mut agent = Command::new("sleep").arg("300").spawn().unwrap();
    let pid = agent.id();
    let domain = format!(
        "linux:{}:{}",
        std::fs::read_to_string("/etc/machine-id").unwrap().trim(),
        std::fs::read_link(format!("/proc/{pid}/ns/pid"))
            .unwrap()
            .display()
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
            ChatBinding::Bound {
                conversation_id, ..
            } => Some(conversation_id.to_string()),
            _ => None,
        })
    });
    let hubs = w.root().join("invites.json");
    std::fs::write(
        &hubs,
        serde_json::to_string(&vec![ha.device("cli", "control")]).unwrap(),
    )
    .unwrap();
    let _ = yahui(&hubs, &["machines", "--wait-count", "2"]);

    let file = w.root().join("notes v2.md");
    std::fs::write(&file, "# notes\n").unwrap();
    let out = lines(&yahui(
        &hubs,
        &["agent", "attach", "B", &conv, file.to_str().unwrap()],
    ));
    let att = out
        .iter()
        .find(|l| l["type"] == "attachment")
        .expect("an attachment line");
    assert_eq!(att["attachment"]["kind"], "upload");
    assert_eq!(att["attachment"]["name"], "notes v2.md");
    let path = att["attachment"]["path"].as_str().unwrap().to_owned();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "# notes\n");

    let out = lines(&yahui(
        &hubs,
        &[
            "agent",
            "send",
            "B",
            &conv,
            "read this",
            "--attach",
            file.to_str().unwrap(),
        ],
    ));
    let receipt = out.iter().find(|l| l["type"] == "receipt").unwrap();
    assert_eq!(receipt["receipt"], "delivered", "{out:?}");
    let log = b.call("fake.input_log", json!({}));
    let last = log.as_array().unwrap().last().unwrap();
    // The same content again for the same conversation: the stored file.
    assert_eq!(last["text"], format!("read this\n\nAttached files:\n{path}").as_str());
    let _ = agent.kill();
}
