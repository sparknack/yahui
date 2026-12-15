//! Attachments (docs/01-overview/01.07-attachments.md) through real hubs
//! with the fake backend: uploads over stream frames, same-machine
//! references, the send with the paths in the agent's syntax, the user
//! message shown with attachment blocks, and the binding to device and
//! target.
//!
//! Real: source daemons (store, admission, journal), hubs (routing, the
//! caller's device and locality, stream windows), the client library
//! (reference first, upload, resume, outbox). Simulated: the agent (a
//! `sleep` with Claude Code's per-process record, records this test
//! appends) and the terminal (the fake backend logs what would be typed).

mod common;
#[path = "support/testhub.rs"]
mod testhub;

use common::*;
use serde_json::{json, Value};
use std::io::Write;
use std::path::Path;
use std::time::Duration;
use yahui_client::{
    AgentWatch, AgentWatchEvent, AttachmentSource, AttachmentState, Client, SendError,
};
use yahui_protocol::agent::{
    Block, ChatBinding, ConversationState, ItemBody, Receipt, PROMPT_SUBMIT,
};
use yahui_protocol::attachment::{AttachmentKind, ANY_TYPE, MAX_BYTES, MAX_PER_MESSAGE};
use yahui_protocol::MachineId;

fn proc_start(pid: u32) -> String {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
    let rest = &stat[stat.rfind(')').unwrap() + 2..];
    rest.split_whitespace().nth(19).unwrap().to_owned()
}

fn pid_domain(pid: u32) -> String {
    let machine = std::fs::read_to_string("/etc/machine-id").unwrap();
    let ns = std::fs::read_link(format!("/proc/{pid}/ns/pid")).unwrap();
    format!("linux:{}:{}", machine.trim(), ns.display())
}

/// A fake Claude Code process with its per-process record.
fn start_agent(config: &Path, sid: &str) -> std::process::Child {
    let agent = std::process::Command::new("sleep")
        .arg("300")
        .spawn()
        .unwrap();
    let pid = agent.id();
    std::fs::write(
        config.join(format!("sessions/{pid}.json")),
        json!({"pid": pid, "sessionId": sid, "cwd": "/w", "procStart": proc_start(pid), "kind": "interactive",
               "entrypoint": "cli", "pidDomain": pid_domain(pid), "status": "idle"})
        .to_string(),
    )
    .unwrap();
    agent
}

fn record(path: &Path, v: Value) {
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .unwrap();
    writeln!(f, "{v}").unwrap();
}

/// A user record written after the send (its timestamp is what tells an
/// echo from older history).
fn user(uuid: &str, text: &str) -> Value {
    json!({"type":"user","uuid":uuid,"parentUuid":null,"sessionId":"s","timestamp":"2099-01-01T00:00:00Z","cwd":"/w",
           "origin":{"kind":"human"},"message":{"role":"user","content":text}})
}

fn input_log(a: &Src) -> Vec<Value> {
    a.call("fake.input_log", json!({}))
        .as_array()
        .cloned()
        .unwrap_or_default()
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
            Err(_) => panic!("{what}: timed out"),
        }
    }
}

fn refused(r: &Receipt) -> &str {
    match r {
        Receipt::Refused { reason, .. } => reason,
        other => panic!("not refused: {other:?}"),
    }
}

/// A Claude Code conversation bound in terminal `term-1` of `a`, with its
/// transcript file.
struct Bound {
    _agent: std::process::Child,
    file: std::path::PathBuf,
    conversation: yahui_protocol::ConversationId,
}

async fn bind_claude(a: &Src, cl: &Client, config: &Path) -> Bound {
    std::fs::create_dir_all(config.join("sessions")).unwrap();
    std::fs::create_dir_all(config.join("projects/-w")).unwrap();
    let sid = "0199a0a0-0000-7000-8000-00000000abcd";
    let agent = start_agent(config, sid);
    a.call(
        "fake.set_terminal",
        json!({"session": "main", "terminal_id": "term-1", "agent": "claude", "pid": agent.id(), "status": "idle"}),
    );
    let rule = "─".repeat(60);
    a.call("fake.set_screen", json!({"session": "main", "terminal_id": "term-1", "text": format!("\n{rule}\n❯ \n{rule}\n  ⏸ manual mode on · ? for shortcuts\n")}));
    let m = a.machine_id();
    let v = wait_catalog(cl, &m, "bound", |v| {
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
    Bound {
        _agent: agent,
        file: config.join(format!("projects/-w/{sid}.jsonl")),
        conversation: conversation_id,
    }
}

fn gateway_id(h: &HubProc) -> String {
    h.info()["gateway_id"].as_str().unwrap().to_owned()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[cfg(target_os = "linux")]
async fn uploads_references_and_sends_through_a_hub() {
    let w = World::new();
    let config = w.root().join("claude");
    let a = w
        .source_env("A", &[("CLAUDE_CONFIG_DIR", config.to_str().unwrap())])
        .start();
    let b = w.source("B").start();
    let run = w.root().join("hub-run");
    std::fs::create_dir_all(&run).unwrap();
    std::fs::set_permissions(&run, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    let sock = run.join("hub.sock");
    let ha = w
        .hub("HA", &a, &[&b])
        .arg("--listen-unix")
        .arg(sock.to_str().unwrap())
        .start();
    wait_hub_online(&ha, &[a.machine_id(), b.machine_id()]).await;
    let ctl = client(vec![ha.device("laptop", "control")]);
    let other = client(vec![ha.device("tablet", "control")]);
    let ro = client(vec![ha.device("phone", "read")]);
    let owner = client(vec![yahui_client::Invite::local(&gateway_id(&ha), &sock)]);
    let m = MachineId::from(a.machine_id());
    let bound = bind_claude(&a, &ctl, &config).await;

    // Capabilities: a control device sees what it may attach; a read
    // device sees nothing.
    let cw = ctl.watch_agent(&m, &bound.conversation, None);
    let s = until(&cw, "caps", |s| s.capabilities().allows(PROMPT_SUBMIT)).await;
    let pol = s
        .capabilities()
        .attachments
        .clone()
        .expect("attachments offered");
    assert_eq!(
        (pol.mime_types, pol.max_bytes, pol.max_count),
        (vec![ANY_TYPE.to_owned()], MAX_BYTES, MAX_PER_MESSAGE as u32)
    );
    let rw = ro.watch_agent(&m, &bound.conversation, None);
    let s = until(&rw, "read caps", |s| {
        s.capabilities().reason(PROMPT_SUBMIT).is_some()
    })
    .await;
    assert!(s.capabilities().attachments.is_none());

    // A read device may not attach (the hub refuses).
    let files = w.root().join("files");
    std::fs::create_dir_all(&files).unwrap();
    let shot = files.join("Screen Shot 1.png");
    std::fs::write(&shot, b"\x89PNG\r\n\x1a\nnot really").unwrap();
    let e = rw
        .attach(AttachmentSource::Path(shot.clone()))
        .unwrap()
        .wait()
        .await
        .unwrap_err();
    assert_eq!(e.code(), "forbidden");

    // A device on the network: the file is uploaded into A's store, under
    // its own name, with progress up to the size.
    let up = cw.attach(AttachmentSource::Path(shot.clone())).unwrap();
    let info = up.wait().await.unwrap();
    assert_eq!(
        (info.kind, info.name.as_str(), info.mime.as_deref()),
        (
            AttachmentKind::Upload,
            "Screen Shot 1.png",
            Some("image/png")
        )
    );
    // The store is beside the source's state directory (its own home), never under `$HOME`.
    assert!(
        info.path.contains("/attachments/att_")
            && !info.path.contains("/.yahui/")
            && info.path.ends_with("/Screen Shot 1.png"),
        "{}",
        info.path
    );
    assert_eq!(
        std::fs::read(&info.path).unwrap(),
        std::fs::read(&shot).unwrap()
    );
    assert_eq!(up.progress().sent, info.size);
    assert!(matches!(up.progress().state, AttachmentState::Ready(_)));

    // The owner on the hub's own socket, the machine is the hub's own: the
    // file is referred to where it is (nothing copied). For B, reached
    // over a bridge, it is uploaded. Pasted bytes are always uploaded.
    let ow = owner.watch_agent(&m, &bound.conversation, None);
    until(&ow, "owner caps", |s| {
        s.capabilities().allows(PROMPT_SUBMIT)
    })
    .await;
    let r = ow
        .attach(AttachmentSource::Path(shot.clone()))
        .unwrap()
        .wait()
        .await
        .unwrap();
    assert_eq!(r.kind, AttachmentKind::Reference);
    assert_eq!(
        r.path,
        std::fs::canonicalize(&shot).unwrap().to_str().unwrap()
    );
    let pasted = ow
        .attach(AttachmentSource::Bytes {
            name: "image.png".into(),
            data: std::sync::Arc::new(b"pasted png".to_vec()),
        })
        .unwrap()
        .wait()
        .await
        .unwrap();
    assert_eq!(pasted.kind, AttachmentKind::Upload);
    // A device asking for a reference is told to upload.
    let tgt = cw.attachment_target().unwrap();
    let e = ctl
        .call(
            &m,
            "attachment.reference",
            json!({"machine_id": m, "target": tgt, "path": shot}),
        )
        .await
        .unwrap_err();
    assert_eq!(e.code().as_deref(), Some("forbidden"));

    // Sending: after the text and a blank line, the lead-in `Attached files:` and one path per line.
    let sent = cw
        .send_prompt_with_attachments(
            "what is wrong here?",
            vec![info.attachment_id.clone()],
            TIMEOUT,
        )
        .await
        .unwrap();
    assert_eq!(sent.receipt, Receipt::Delivered, "{sent:?}");
    let log = input_log(&a);
    let typed = format!("what is wrong here?\n\nAttached files:\n{}", info.path);
    assert_eq!(log.last().unwrap()["text"], typed.as_str());
    assert_eq!(
        log.last().unwrap()["bytes"],
        format!("\x1b[200~{typed}\x1b[201~\r")
    );
    // The agent's echo shows the user's text and an image block.
    record(&bound.file, user("u1", &typed));
    let s = until(&cw, "echo", |s| {
        s.items().iter().any(|i| i.id.as_str() == "u:u1")
    })
    .await;
    let items = s.items();
    let it = items.iter().find(|i| i.id.as_str() == "u:u1").unwrap();
    let ItemBody::UserMessage(msg) = &it.body else {
        panic!("{it:?}")
    };
    assert_eq!(msg.blocks.len(), 2, "{msg:?}");
    assert!(
        matches!(&msg.blocks[0], Block::Text { body } if body.text.as_deref() == Some("what is wrong here?"))
    );
    match &msg.blocks[1] {
        Block::Image(i) => {
            assert_eq!(i.attachment_id.as_ref(), Some(&info.attachment_id));
            assert_eq!(
                (i.path.as_deref(), i.size, i.name.as_deref()),
                (
                    Some(info.path.as_str()),
                    Some(info.size),
                    Some("Screen Shot 1.png")
                )
            );
        }
        other => panic!("{other:?}"),
    }
    let deadline = tokio::time::Instant::now() + TIMEOUT;
    while !cw.outbox().is_empty() && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(cw.outbox().is_empty(), "{:?}", cw.outbox());
    // The image previews from its path (files.read, link scope).
    let read = ctl
        .call(&m, "files.read", json!({"machine_id": m, "scope": {"kind": "link", "conversation_id": bound.conversation}, "path": info.path, "offset": 0}))
        .await
        .unwrap();
    assert_eq!(read["kind"], "image");

    // The owner sends its reference and the pasted image, no text: the
    // lead-in and the paths alone, the original file's path as it is.
    let sent = ow
        .send_prompt_with_attachments(
            "",
            vec![r.attachment_id.clone(), pasted.attachment_id.clone()],
            TIMEOUT,
        )
        .await
        .unwrap();
    assert_eq!(sent.receipt, Receipt::Delivered, "{sent:?}");
    let typed = format!("Attached files:\n{}\n{}", r.path, pasted.path);
    assert_eq!(input_log(&a).last().unwrap()["text"], typed.as_str());
    assert_eq!(
        input_log(&a).last().unwrap()["bytes"],
        format!("\x1b[200~{typed}\x1b[201~\r")
    );

    // Another device cannot use the id; nor more than ten; nor an
    // unfinished upload; nor after abort.
    let otw = other.watch_agent(&m, &bound.conversation, None);
    until(&otw, "other caps", |s| {
        s.capabilities().allows(PROMPT_SUBMIT)
    })
    .await;
    let r2 = otw
        .send_prompt_with_attachments("x", vec![info.attachment_id.clone()], TIMEOUT)
        .await
        .unwrap();
    assert_eq!(refused(&r2.receipt), "attachment_unknown");
    otw.dismiss(&r2.command_id);
    let r2 = cw
        .send_prompt_with_attachments(
            "x",
            vec![info.attachment_id.clone(); MAX_PER_MESSAGE + 1],
            TIMEOUT,
        )
        .await
        .unwrap();
    assert_eq!(refused(&r2.receipt), "too_many");
    cw.dismiss(&r2.command_id);
    let begun = ctl
        .call(&m, "attachment.begin", json!({"machine_id": m, "target": tgt, "name": "half.txt", "size": 4, "sha256": "ab".repeat(32)}))
        .await
        .unwrap();
    let r2 = cw
        .send_prompt_with_attachments(
            "x",
            vec![begun["attachment_id"].as_str().unwrap().into()],
            TIMEOUT,
        )
        .await
        .unwrap();
    assert_eq!(refused(&r2.receipt), "attachment_incomplete");
    cw.dismiss(&r2.command_id);
    assert!(ctl.attachment_abort(&m, &info.attachment_id).await.unwrap());
    assert!(!Path::new(&info.path).exists());
    let r2 = cw
        .send_prompt_with_attachments("x", vec![info.attachment_id.clone()], TIMEOUT)
        .await
        .unwrap();
    assert_eq!(refused(&r2.receipt), "attachment_unknown");
    cw.dismiss(&r2.command_id);
    // A wrong target (another conversation's binding) at begin.
    let mut bad = tgt.clone();
    bad.binding_token = "bt_other".into();
    let e = ctl
        .call(&m, "attachment.begin", json!({"machine_id": m, "target": bad, "name": "a.txt", "size": 1, "sha256": "ab".repeat(32)}))
        .await
        .unwrap_err();
    assert_eq!(e.code().as_deref(), Some("binding_changed"));

    // A larger file (8 MiB) and one at the cap; one byte more is refused
    // before anything is sent.
    let big = files.join("dump.bin");
    let data: Vec<u8> = (0..8 * 1024 * 1024u32).map(|i| (i % 251) as u8).collect();
    std::fs::write(&big, &data).unwrap();
    let mut att = cw.attach(AttachmentSource::Path(big.clone())).unwrap();
    let mut seen = Vec::new();
    while let Some(p) = att.changed().await {
        seen.push(p.sent);
        if !matches!(
            p.state,
            AttachmentState::Preparing | AttachmentState::Uploading
        ) {
            break;
        }
    }
    let i = att.wait().await.unwrap();
    assert_eq!(std::fs::read(&i.path).unwrap(), data);
    assert!(seen.windows(2).all(|w| w[0] <= w[1]), "{seen:?}");
    let cap = files.join("cap.bin");
    std::fs::File::create(&cap)
        .unwrap()
        .set_len(MAX_BYTES)
        .unwrap();
    let i = cw
        .attach(AttachmentSource::Path(cap.clone()))
        .unwrap()
        .wait()
        .await
        .unwrap();
    assert_eq!(i.size, MAX_BYTES);
    let over = files.join("over.bin");
    std::fs::File::create(&over)
        .unwrap()
        .set_len(MAX_BYTES + 1)
        .unwrap();
    assert_eq!(
        cw.attach(AttachmentSource::Path(over))
            .unwrap()
            .wait()
            .await
            .unwrap_err()
            .code(),
        "too_large"
    );

    // A machine reached over a bridge: even the owner uploads there.
    let mb = MachineId::from(b.machine_id());
    let e = owner
        .call(
            &mb,
            "attachment.reference",
            json!({"machine_id": mb, "target": tgt, "path": shot}),
        )
        .await
        .unwrap_err();
    assert_eq!(e.code().as_deref(), Some("forbidden"));

    // Cancel: the upload stops and the machine drops it.
    let slow = files.join("slow.bin");
    std::fs::write(&slow, vec![1u8; 16 * 1024 * 1024]).unwrap();
    let att = cw.attach(AttachmentSource::Path(slow)).unwrap();
    att.cancel();
    assert_eq!(att.wait().await.unwrap_err().code(), "cancelled");

    // Not bound any more: no target.
    match ro
        .watch_agent(&m, &yahui_protocol::ConversationId::from("cv_none"), None)
        .attach(AttachmentSource::Path(shot))
    {
        Err(SendError::NotBound) => {}
        other => panic!("{other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[cfg(target_os = "linux")]
async fn an_upload_resumes_and_its_id_works_through_another_hub() {
    let w = World::new();
    let config = w.root().join("claude");
    let b = w
        .source_env("B", &[("CLAUDE_CONFIG_DIR", config.to_str().unwrap())])
        .start();
    let a = w.source("A").start();
    let c = w.source("C").start();
    let mut ha = w.hub("HA", &a, &[&b]).start();
    let mut hc = w.hub("HC", &c, &[&b]).start();
    wait_hub_online(&ha, &[a.machine_id(), b.machine_id()]).await;
    wait_hub_online(&hc, &[c.machine_id(), b.machine_id()]).await;
    // One device paired with both hubs (one key).
    let first = ha.device("mac", "control");
    let second = hc.device_like("mac", "control", &first);
    let cl = client(vec![first, second]);
    wait_machines(&cl, &[a.machine_id(), b.machine_id(), c.machine_id()]).await;
    let mb = MachineId::from(b.machine_id());
    let bound = bind_claude(&b, &cl, &config).await;
    let cw = cl.watch_agent(&mb, &bound.conversation, None);
    until(&cw, "caps", |s| s.capabilities().allows(PROMPT_SUBMIT)).await;
    let tgt = cw.attachment_target().unwrap();

    // Half an upload by hand, then the client library resumes it from
    // what the machine has.
    let data: Vec<u8> = (0..3 * 1024 * 1024u32).map(|i| (i % 253) as u8).collect();
    let path = w.root().join("data.bin");
    std::fs::write(&path, &data).unwrap();
    let sha = {
        use sha2::Digest;
        sha2::Sha256::digest(&data)
            .iter()
            .map(|x| format!("{x:02x}"))
            .collect::<String>()
    };
    let begun = cl
        .call(&mb, "attachment.begin", json!({"machine_id": mb, "target": tgt, "name": "data.bin", "size": data.len(), "sha256": sha}))
        .await
        .unwrap();
    assert_eq!(begun["received"], 0);
    let id = begun["attachment_id"].as_str().unwrap().to_owned();
    let conn = cl.route_conn(&mb).unwrap();
    let sid = conn.new_stream_id();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let pump = yahui_protocol::forward::pump::Pump::with_io(
        sid,
        std::io::Cursor::new(data[..1024 * 1024].to_vec()),
        tokio::io::sink(),
        conn.stream_sink(),
        Default::default(),
        Default::default(),
        move |e| {
            let _ = tx.send(e);
        },
    );
    assert!(conn.add_stream(pump.clone()));
    conn.request(
        "attachment.write",
        json!({"machine_id": mb, "attachment_id": id, "offset": 0, "stream_id": sid}),
    )
    .await
    .unwrap();
    pump.start();
    rx.recv().await.unwrap();
    // Finishing now: incomplete; beginning again says where to go on.
    let e = cl
        .call(
            &mb,
            "attachment.finish",
            json!({"machine_id": mb, "attachment_id": id}),
        )
        .await
        .unwrap_err();
    assert_eq!(e.code().as_deref(), Some("attachment_incomplete"));
    let again = cl
        .call(&mb, "attachment.begin", json!({"machine_id": mb, "target": tgt, "name": "data.bin", "size": data.len(), "sha256": sha}))
        .await
        .unwrap();
    assert_eq!(
        (again["attachment_id"].as_str(), again["received"].as_u64()),
        (Some(id.as_str()), Some(1024 * 1024))
    );
    let i = cw
        .attach(AttachmentSource::Path(path.clone()))
        .unwrap()
        .wait()
        .await
        .unwrap();
    assert_eq!(i.attachment_id.as_str(), id);
    assert_eq!(std::fs::read(&i.path).unwrap(), data);

    // The selected hub dies: the id still works through the other one (the
    // device is the same key on both).
    let sel = cl.machine(&mb).unwrap().selected_hub.unwrap();
    if sel == 0 {
        ha.kill();
    } else {
        hc.kill();
    }
    cl.wait_for(TIMEOUT, |c| {
        c.machine(&mb)
            .and_then(|m| m.selected_hub)
            .filter(|h| *h != sel)
    })
    .await
    .expect("the route moved");
    let cw2 = cl.watch_agent(&mb, &bound.conversation, None);
    until(&cw2, "caps again", |s| {
        s.capabilities().allows(PROMPT_SUBMIT)
    })
    .await;
    let sent = cw2
        .send_prompt_with_attachments("check", vec![i.attachment_id.clone()], TIMEOUT)
        .await
        .unwrap();
    assert_eq!(sent.receipt, Receipt::Delivered, "{sent:?}");
    assert_eq!(
        input_log(&b).last().unwrap()["text"],
        format!("check\n\nAttached files:\n{}", i.path).as_str()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[cfg(target_os = "linux")]
async fn an_upload_through_the_relay() {
    use yahui_relay::server::TestRelay;
    let w = World::new();
    let config = w.root().join("claude");
    let src = w
        .source_env("R", &[("CLAUDE_CONFIG_DIR", config.to_str().unwrap())])
        .start();
    let token = yahui_relay::new_token();
    let relay = TestRelay::start(
        "127.0.0.1:0".parse().unwrap(),
        vec![yahui_relay::token_sha256(&token)],
    )
    .await
    .unwrap();
    let bridge = src.bridge();
    let h = testhub::TestHub::start_with(move |cfg| {
        cfg.providers = vec![std::sync::Arc::new(yahui_hub::discovery::LocalProvider {
            label: "R".into(),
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
    // The phone reaches the hub only through the relay.
    let relayed = yahui_client::Invite {
        addresses: vec![],
        ..inv
    };
    let mut o = fast_options();
    o.connect.relay_delay = Duration::from_millis(50);
    let cl = Client::start(vec![relayed], o);
    wait_machines(&cl, &[src.machine_id()]).await;
    assert!(cl.hub_connection(0).unwrap().is_relayed());
    let m = MachineId::from(src.machine_id());
    let bound = bind_claude(&src, &cl, &config).await;
    let cw = cl.watch_agent(&m, &bound.conversation, None);
    until(&cw, "caps", |s| s.capabilities().allows(PROMPT_SUBMIT)).await;

    // The phone is a device: its photo is uploaded although the hub's link
    // to the machine is local.
    let data: Vec<u8> = (0..2 * 1024 * 1024u32).map(|i| (i % 249) as u8).collect();
    let i = cw
        .attach(AttachmentSource::Bytes {
            name: "IMG_0001.HEIC".into(),
            data: std::sync::Arc::new(data.clone()),
        })
        .unwrap()
        .wait()
        .await
        .unwrap();
    assert_eq!(
        (i.kind, i.mime.as_deref()),
        (AttachmentKind::Upload, Some("image/heic"))
    );
    assert_eq!(std::fs::read(&i.path).unwrap(), data);
    let e = cl
        .call(
            &m,
            "attachment.reference",
            json!({"machine_id": m, "target": cw.attachment_target().unwrap(), "path": i.path}),
        )
        .await
        .unwrap_err();
    assert_eq!(e.code().as_deref(), Some("forbidden"));
    let sent = cw
        .send_prompt_with_attachments("from the phone", vec![i.attachment_id.clone()], TIMEOUT)
        .await
        .unwrap();
    assert_eq!(sent.receipt, Receipt::Delivered, "{sent:?}");
    assert_eq!(
        input_log(&src).last().unwrap()["text"],
        format!("from the phone\n\nAttached files:\n{}", i.path).as_str()
    );
}
