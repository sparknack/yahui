//! Image attachments delivered to Codex as real image attachments
//! (docs/01-overview/01.07-attachments.md, "Images as image inputs"): each
//! image is pasted on its own before the text, then the text with the other
//! files' paths, then the submit key once, under one admission; the echo
//! (Codex's `user_message` with `[Image #n]` placeholders and
//! `local_images`) is shown as the user's text plus the attachment blocks.
//!
//! Real: source (admission, the write gate, the Codex reader, the echo
//! matcher, the journal), hub, client library. Simulated: Codex (a process
//! holding a rollout open, records this test writes by hand in the shape of
//! Codex's public protocol) and the terminal (the fake backend logs what
//! would be typed).

mod common;

use common::*;
use serde_json::{json, Value};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;
use yahui_client::{AgentWatch, AgentWatchEvent, AttachmentSource};
use yahui_protocol::agent::{
    AttachmentId, Block, ChatBinding, ConversationState, ItemBody, Receipt, UnavailableReason,
    PROMPT_SUBMIT,
};
use yahui_protocol::attachment::AttachmentInfo;
use yahui_protocol::command::CommandState;
use yahui_protocol::MachineId;

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01";

fn screen() -> String {
    "\x1b[0m\n\x1b[1m› \x1b[0m\x1b[2mAsk Codex to do anything\x1b[0m\n\n  GPT-6-Luna low · Context 90% left · proj · main\n".to_owned()
}

async fn until(
    w: &AgentWatch,
    what: &str,
    f: impl Fn(&ConversationState) -> bool,
) -> ConversationState {
    let mut ev = w.subscribe();
    let deadline = tokio::time::Instant::now() + TIMEOUT;
    loop {
        if let Some(s) = w.state() {
            if f(&s) {
                return s;
            }
        }
        match tokio::time::timeout_at(deadline, ev.recv()).await {
            Ok(Ok(AgentWatchEvent::Closed { reason })) => panic!("{what}: closed: {reason}"),
            Ok(_) => {}
            Err(_) => panic!(
                "{what}: timed out; caps {:?}",
                w.state().map(|s| s.capabilities().clone())
            ),
        }
    }
}

async fn settle(
    w: &AgentWatch,
    sent: yahui_client::Sent,
) -> (Receipt, yahui_protocol::command::Command) {
    let deadline = tokio::time::Instant::now() + TIMEOUT;
    loop {
        let rec = w.check(&sent.command_id).await.unwrap();
        let r = Receipt::of(&rec);
        if r != Receipt::Pending || tokio::time::Instant::now() > deadline {
            return (r, rec);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

fn input_log(a: &Src) -> Vec<Value> {
    a.call("fake.input_log", json!({}))
        .as_array()
        .cloned()
        .unwrap_or_default()
}

fn append(path: &Path, v: Value) {
    let mut f = std::fs::OpenOptions::new().append(true).open(path).unwrap();
    writeln!(f, "{v}").unwrap();
}

/// Codex's record of a submitted message (`event_msg` / `user_message`):
/// the text with the image placeholders before it, the local images.
fn user_message(message: &str, local_images: &[&str]) -> Value {
    json!({"timestamp": "2099-01-01T00:00:00Z", "type": "event_msg",
           "payload": {"type": "user_message", "message": message, "local_images": local_images}})
}

fn paste(text: &str) -> String {
    format!("\x1b[200~{text}\x1b[201~")
}

/// The user messages of the conversation, newest last.
fn user_blocks(s: &ConversationState) -> Vec<Vec<Block>> {
    s.items()
        .iter()
        .filter_map(|i| match &i.body {
            ItemBody::UserMessage(m) => Some(m.blocks.clone()),
            _ => None,
        })
        .collect()
}

fn image_of(b: &Block) -> Option<&AttachmentId> {
    match b {
        Block::Image(i) => i.attachment_id.as_ref(),
        _ => None,
    }
}

async fn attach(w: &AgentWatch, path: &Path) -> AttachmentInfo {
    w.attach(AttachmentSource::Path(path.to_path_buf()))
        .unwrap()
        .wait()
        .await
        .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[cfg(target_os = "linux")]
async fn images_are_pasted_one_by_one_before_the_text() {
    let w = World::new();
    let codex = w.root().join("codex");
    let dir = codex.join("sessions/2026/11/26");
    std::fs::create_dir_all(&dir).unwrap();
    let sid = "0199a0a0-0000-7000-8000-0000000c1a01";
    let rollout: PathBuf = dir.join(format!("rollout-2026-11-26T00-00-00-{sid}.jsonl"));
    std::fs::write(
        &rollout,
        format!("{}\n", json!({"timestamp": "2026-11-26T00:00:00Z", "type": "session_meta", "payload": {"id": sid, "source": "cli", "cwd": "/w", "cli_version": "0.170.0"}})),
    )
    .unwrap();
    // Codex holds its rollout open.
    let mut agent = std::process::Command::new("sh")
        .args([
            "-c",
            "exec 3>>\"$0\"; exec sleep 300",
            rollout.to_str().unwrap(),
        ])
        .spawn()
        .unwrap();
    let a = w
        .source_env("A", &[("CODEX_HOME", codex.to_str().unwrap())])
        .start();
    let ha = w.hub("HA", &a, &[]).start();
    let ctl = client(vec![ha.device("laptop", "control")]);
    let m = MachineId::from(a.machine_id());
    a.call(
        "fake.set_screen",
        json!({"session": "main", "terminal_id": "term-1", "text": screen()}),
    );
    a.call("fake.set_terminal", json!({"session": "main", "terminal_id": "term-1", "agent": "codex", "pid": agent.id(), "status": "idle"}));
    let v = wait_catalog(&ctl, m.as_str(), "bound", |v| {
        v.state
            .terminals()
            .any(|t| matches!(t.chat_binding, ChatBinding::Bound { .. }))
    })
    .await;
    let t = v
        .state
        .terminals()
        .find(|t| matches!(t.chat_binding, ChatBinding::Bound { .. }))
        .unwrap()
        .clone();
    let ChatBinding::Bound {
        conversation_id, ..
    } = t.chat_binding.clone()
    else {
        unreachable!()
    };
    let cw = ctl.watch_agent(&m, &conversation_id, None);
    until(&cw, "caps", |s| s.capabilities().allows(PROMPT_SUBMIT)).await;

    let files = w.root().join("files");
    std::fs::create_dir_all(&files).unwrap();
    let write = |name: &str, data: &[u8]| {
        let p = files.join(name);
        std::fs::write(&p, data).unwrap();
        p
    };
    let one = attach(&cw, &write("one.png", PNG)).await;
    let two = attach(&cw, &write("Two Shot.png", PNG)).await;
    let notes = attach(&cw, &write("notes.txt", b"PELICAN-42\n")).await;
    let fake_png = attach(&cw, &write("fake.png", b"not an image")).await;
    let heic = attach(&cw, &write("photo.heic", b"\0\0\0\x18ftypheic")).await;

    // Mixed: image, file, image. Each image is its own paste (a path with a
    // space in single quotes: Codex reads one shell word), in order, then
    // the text with the file's path, then Enter once.
    let before = input_log(&a).len();
    let sent = cw
        .send_prompt_with_attachments(
            "what is in these?",
            vec![
                one.attachment_id.clone(),
                notes.attachment_id.clone(),
                two.attachment_id.clone(),
            ],
            TIMEOUT,
        )
        .await
        .unwrap();
    let (r, rec) = settle(&cw, sent).await;
    assert_eq!(r, Receipt::Delivered, "{rec:?}");
    let log = input_log(&a)[before..].to_vec();
    let text = format!("what is in these?\n\nAttached files:\n{}", notes.path);
    let kinds: Vec<&str> = log.iter().map(|e| e["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["paste", "paste", "prompt"], "{log:?}");
    assert_eq!(log[0]["bytes"], paste(&one.path));
    assert_eq!(log[1]["bytes"], paste(&format!("'{}'", two.path)));
    assert_eq!(log[2]["text"], text.as_str());
    assert_eq!(log[2]["bytes"], format!("{}\r", paste(&text)));
    let all: String = log.iter().map(|e| e["bytes"].as_str().unwrap()).collect();
    assert_eq!(all.matches('\r').count(), 1, "submitted once");

    // A second send right after: nothing left over, the gate is open.
    let next = cw.send_prompt("and now?", TIMEOUT).await.unwrap();
    let (r, rec) = settle(&cw, next).await;
    assert_eq!(r, Receipt::Delivered, "{rec:?}");
    assert_eq!(input_log(&a).last().unwrap()["text"], "and now?");

    // Codex's record: placeholders, the text, the images (a copy of the
    // second, the first by the path pasted). The chat shows the user's text,
    // the two images by their attachment blocks (matched by path, then by
    // order) and the file.
    append(
        &rollout,
        user_message(
            &format!("[Image #1] [Image #2] {text}"),
            &["/tmp/codex-pasted/7f3a.png", &one.path],
        ),
    );
    append(&rollout, user_message("and now?", &[]));
    let s = until(&cw, "echo", |s| user_blocks(s).len() >= 2).await;
    let msgs = user_blocks(&s);
    let b = &msgs[msgs.len() - 2];
    assert_eq!(b.len(), 4, "{b:?}");
    assert!(
        matches!(&b[0], Block::Text { body } if body.text.as_deref() == Some("what is in these?")),
        "{b:?}"
    );
    assert_eq!(image_of(&b[1]), Some(&two.attachment_id));
    assert_eq!(image_of(&b[2]), Some(&one.attachment_id));
    match &b[1] {
        Block::Image(i) => assert_eq!(
            (i.name.as_deref(), i.size, i.path.as_deref()),
            (
                Some("Two Shot.png"),
                Some(two.size),
                Some(two.path.as_str())
            )
        ),
        _ => unreachable!(),
    }
    assert!(
        matches!(&b[3], Block::File(f) if f.attachment_id.as_ref() == Some(&notes.attachment_id)),
        "{b:?}"
    );
    let deadline = tokio::time::Instant::now() + TIMEOUT;
    while !cw.outbox().is_empty() && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(cw.outbox().is_empty(), "{:?}", cw.outbox());

    // Images only: the paste, then the submit key alone, once.
    let before = input_log(&a).len();
    let sent = cw
        .send_prompt_with_attachments("", vec![one.attachment_id.clone()], TIMEOUT)
        .await
        .unwrap();
    let (r, rec) = settle(&cw, sent).await;
    assert_eq!(r, Receipt::Delivered, "{rec:?}");
    let log = input_log(&a)[before..].to_vec();
    assert_eq!(log.len(), 2, "{log:?}");
    assert_eq!(
        (log[0]["kind"].as_str(), log[0]["bytes"].as_str()),
        (Some("paste"), Some(paste(&one.path).as_str()))
    );
    assert_eq!(
        (
            log[1]["kind"].as_str(),
            log[1]["key"].as_str(),
            log[1]["bytes"].as_str()
        ),
        (Some("key"), Some("enter"), Some("\r"))
    );
    append(&rollout, user_message("[Image #1]", &[&one.path]));
    let s = until(&cw, "image echo", |s| user_blocks(s).len() >= 3).await;
    let b = user_blocks(&s).pop().unwrap();
    assert_eq!(b.len(), 1, "{b:?}");
    assert_eq!(image_of(&b[0]), Some(&one.attachment_id));

    // Not images to Codex: a .png that is not one and a HEIC stay paths in
    // the one paste, as before.
    let before = input_log(&a).len();
    let sent = cw
        .send_prompt_with_attachments(
            "check",
            vec![
                fake_png.attachment_id.clone(),
                heic.attachment_id.clone(),
                notes.attachment_id.clone(),
            ],
            TIMEOUT,
        )
        .await
        .unwrap();
    let (r, _) = settle(&cw, sent).await;
    assert_eq!(r, Receipt::Delivered);
    let log = input_log(&a)[before..].to_vec();
    assert_eq!(log.len(), 1, "{log:?}");
    assert_eq!(
        log[0]["text"],
        format!("check\n\nAttached files:\n{}\n{}\n{}", fake_png.path, heic.path, notes.path).as_str()
    );

    // A runtime that cannot paste without submitting (herdr-core): images
    // stay paths in the text.
    a.call(
        "fake.capability",
        json!({"session": "main", "name": "agent.paste", "on": false}),
    );
    wait_catalog(&ctl, m.as_str(), "agent.paste false", |v| {
        // (the other fake runtime keeps it: one without it is enough)
        v.state
            .runtimes()
            .any(|r| !r.capabilities.iter().any(|c| c == "agent.paste"))
    })
    .await;
    let before = input_log(&a).len();
    let sent = cw
        .send_prompt_with_attachments("plain", vec![one.attachment_id.clone()], TIMEOUT)
        .await
        .unwrap();
    let (r, _) = settle(&cw, sent).await;
    assert_eq!(r, Receipt::Delivered);
    let log = input_log(&a)[before..].to_vec();
    assert_eq!(
        (log.len(), log[0]["text"].as_str()),
        (1, Some(format!("plain\n\nAttached files:\n{}", one.path).as_str())),
        "{log:?}"
    );
    a.call(
        "fake.capability",
        json!({"session": "main", "name": "agent.paste", "on": true}),
    );
    wait_catalog(&ctl, m.as_str(), "agent.paste true", |v| {
        v.state
            .runtimes()
            .all(|r| r.capabilities.iter().any(|c| c == "agent.paste"))
    })
    .await;

    // The first paste refused: nothing typed, a plain refusal, the gate open.
    a.call(
        "fake.input_fault",
        json!({"code": "binding_changed", "reason": "binding_changed"}),
    );
    let before = input_log(&a).len();
    let sent = cw
        .send_prompt_with_attachments("x", vec![one.attachment_id.clone()], TIMEOUT)
        .await
        .unwrap();
    let (r, rec) = settle(&cw, sent.clone()).await;
    assert!(matches!(r, Receipt::Refused { .. }), "{rec:?}");
    assert_eq!(input_log(&a).len(), before);
    cw.dismiss(&sent.command_id);

    // A failure midway (the second image's paste): the first is in the box,
    // so the outcome is unknown, with what was pasted; the terminal is held
    // until the user resolves it, and nothing more is typed.
    a.call(
        "fake.input_fault",
        json!({"code": "runtime_offline", "after": 1}),
    );
    let before = input_log(&a).len();
    let sent = cw
        .send_prompt_with_attachments(
            "both",
            vec![one.attachment_id.clone(), two.attachment_id.clone()],
            TIMEOUT,
        )
        .await
        .unwrap();
    let (r, rec) = settle(&cw, sent.clone()).await;
    assert!(
        matches!(r, Receipt::Unknown { .. }),
        "{rec:?} {:#?}",
        &input_log(&a)[before..]
    );
    assert_eq!(rec.state, CommandState::OutcomeUnknown);
    let e = rec.error.clone().unwrap();
    let d = e.details.clone().unwrap();
    assert_eq!(
        (
            d["pasted_images"].as_u64(),
            d["images"].as_u64(),
            d["failed_step"].as_str()
        ),
        (Some(1), Some(2), Some("image_paste")),
        "{e:?}"
    );
    assert!(e.message.contains("[Image #n]"), "{}", e.message);
    assert_eq!(input_log(&a).len(), before + 1, "only the first paste");
    until(&cw, "held", |s| {
        s.capabilities().reason(PROMPT_SUBMIT) == Some(UnavailableReason::OutcomeUnknown)
    })
    .await;
    let r = cw.send_prompt("refused while held", TIMEOUT).await.unwrap();
    assert!(
        matches!(&r.receipt, Receipt::Refused { reason, .. } if reason == "outcome_unknown"),
        "{r:?}"
    );
    cw.dismiss(&r.command_id);
    cw.resolve(&sent.command_id).await.unwrap();
    until(&cw, "free", |s| s.capabilities().allows(PROMPT_SUBMIT)).await;

    // A failure of the text and submit after the pastes: unknown as well.
    a.call(
        "fake.input_fault",
        json!({"code": "agent_blocked", "reason": "at_terminal_prompt", "after": 1}),
    );
    let sent = cw
        .send_prompt_with_attachments("late", vec![one.attachment_id.clone()], TIMEOUT)
        .await
        .unwrap();
    let (r, rec) = settle(&cw, sent.clone()).await;
    assert!(matches!(r, Receipt::Unknown { .. }), "{rec:?}");
    let d = rec.error.unwrap().details.unwrap();
    assert_eq!(
        (
            d["pasted_images"].as_u64(),
            d["failed_step"].as_str(),
            d["cause"].as_str()
        ),
        (Some(1), Some("submit"), Some("agent_blocked"))
    );
    cw.resolve(&sent.command_id).await.unwrap();

    let _ = agent.kill();
    let _ = agent.wait();
}
