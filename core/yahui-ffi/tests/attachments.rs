//! Attachments as Swift drives them: the policy, a pasted image uploaded
//! with progress, the send with it, removing an uploaded one, a cancel.

#[path = "../../yahui-hub/tests/common/mod.rs"]
mod common;

use common::{wait_hub_online, wait_sync, World, TIMEOUT};
use serde_json::json;
use std::time::{Duration, Instant};
use yahui_ffi::*;
use yahui_protocol::agent::ChatBinding;

fn proc_start(pid: u32) -> String {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
    let rest = &stat[stat.rfind(')').unwrap() + 2..];
    rest.split_whitespace().nth(19).unwrap().to_owned()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[cfg(target_os = "linux")]
async fn attach_pasted_bytes_and_send() {
    let w = World::new();
    let config = w.root().join("claude");
    std::fs::create_dir_all(config.join("sessions")).unwrap();
    std::fs::create_dir_all(config.join("projects/-w")).unwrap();
    let a = w.source("A").start();
    let b = w
        .source_env("B", &[("CLAUDE_CONFIG_DIR", config.to_str().unwrap())])
        .start();
    let ha = w.hub("HA", &a, &[&b]).start();
    let bm = b.machine_id();
    wait_hub_online(&ha, &[a.machine_id(), bm.clone()]).await;
    let mut agent = std::process::Command::new("sleep")
        .arg("300")
        .spawn()
        .unwrap();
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
        json!({"pid": pid, "sessionId": "0199a0a0-0000-7000-8000-00000000abcd", "cwd": "/w", "procStart": proc_start(pid),
               "kind": "interactive", "entrypoint": "cli", "pidDomain": domain, "status": "idle"})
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

    let c = YahuiClient::new(
        serde_json::to_string(&ha.device("mac", "control")).unwrap(),
        ClientConfig {
            connect_timeout_ms: 3000,
            ..ClientConfig::default()
        },
    )
    .unwrap();
    c.wait_discovery().await.unwrap();
    let watch = c.watch_conversation(bm.clone(), conv, None, None, false, None).unwrap();
    let deadline = Instant::now() + TIMEOUT;
    let policy = loop {
        if let Some(p) = watch.attachment_policy() {
            break p;
        }
        assert!(Instant::now() < deadline, "no attachment policy");
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    assert_eq!(
        (policy.mime_types, policy.max_bytes, policy.max_count),
        (vec!["*/*".to_owned()], 20 * 1024 * 1024, 10)
    );

    // A pasted screenshot: uploaded, progress up to its size.
    let data = vec![42u8; 600 * 1024];
    let h = watch
        .attach_bytes("Pasted image.png".into(), data.clone(), None)
        .unwrap();
    let mut last = h.progress();
    while let Some(p) = tokio::time::timeout(TIMEOUT, h.clone().next())
        .await
        .unwrap()
    {
        assert!(p.sent >= last.sent);
        last = p;
    }
    // A tiny one that ends before anyone asks (the phone's first chip): the
    // first next() still hands over its last state, never None at Preparing.
    let tiny = watch.attach_bytes("tiny.png".into(), vec![7u8; 70], None).unwrap();
    // Done before anyone asks (progress() reads without taking the change).
    let t0 = std::time::Instant::now();
    while !matches!(tiny.progress().state, yahui_ffi::AttachmentStateRecord::Ready { .. }) {
        assert!(t0.elapsed() < TIMEOUT, "the tiny upload ends");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let first = tokio::time::timeout(TIMEOUT, tiny.clone().next()).await.unwrap();
    assert!(
        matches!(first.as_ref().map(|p| &p.state), Some(yahui_ffi::AttachmentStateRecord::Ready { .. })),
        "{first:?}"
    );
    assert!(tokio::time::timeout(TIMEOUT, tiny.clone().next()).await.unwrap().is_none());

    let rec = h.clone().wait().await.unwrap();
    assert_eq!(
        (
            rec.kind.as_str(),
            rec.name.as_str(),
            rec.size,
            rec.mime.as_deref()
        ),
        (
            "upload",
            "Pasted image.png",
            data.len() as u64,
            Some("image/png")
        )
    );
    assert!(matches!(
        h.progress().state,
        AttachmentStateRecord::Ready { .. }
    ));
    assert_eq!(std::fs::read(&rec.path).unwrap(), data);

    let sent = watch
        .clone()
        .send_prompt_with_attachments("see the screenshot".into(), vec![rec.attachment_id.clone()], false, None)
        .await
        .unwrap();
    assert_eq!(sent.receipt, "delivered", "{sent:?}");
    let log = b.call("fake.input_log", json!({}));
    assert_eq!(
        log.as_array().unwrap().last().unwrap()["text"],
        format!("see the screenshot\n\nAttached files:\n{}", rec.path).as_str()
    );

    // Removing an uploaded chip; a cancelled one.
    assert!(c
        .clone()
        .attachment_abort(bm.clone(), rec.attachment_id.clone())
        .await
        .unwrap());
    assert!(!std::path::Path::new(&rec.path).exists());
    let h = watch
        .attach_bytes("big.bin".into(), vec![1u8; 8 * 1024 * 1024], None)
        .unwrap();
    h.cancel();
    match h.clone().wait().await {
        Err(FfiError::Refused { code, .. }) => assert_eq!(code, "cancelled"),
        other => panic!("{other:?}"),
    }
    let _ = agent.kill();
}
