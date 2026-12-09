//! The agent read path through a real hub with the fake backend (runs by
//! default; the Herdr version is yahui-cli/tests/live_agent.rs).
//!
//! Real: source daemon (binder, reader, watch), hub (routing, read
//! permission), client library (watch, reducer, history, content reads).
//! Simulated: the agent process is a `sleep` this test starts; the test
//! writes the per-process record a Claude Code process writes for itself
//! (in the observed shape) and appends transcript records in the
//! documented format.

mod common;

use common::*;
use serde_json::{json, Value};
use std::io::Write;
use std::path::Path;
use yahui_client::AgentWatchEvent;
use yahui_protocol::agent::{ChatBinding, ItemBody};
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

fn record(path: &Path, v: Value) {
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(path).unwrap();
    writeln!(f, "{v}").unwrap();
}

fn prompt(uuid: &str, text: &str) -> Value {
    json!({"type":"user","uuid":uuid,"parentUuid":null,"sessionId":"s","timestamp":"2026-01-01T00:00:00Z","cwd":"/w",
           "origin":{"kind":"human"},"message":{"role":"user","content":text}})
}

fn answer(uuid: &str, msg: &str, text: &str) -> Value {
    json!({"type":"assistant","uuid":uuid,"sessionId":"s","timestamp":"2026-01-01T00:00:01Z","cwd":"/w",
           "message":{"id":msg,"role":"assistant","model":"m","stop_reason":"end_turn","content":[{"type":"text","text":text}]}})
}

#[tokio::test(flavor = "multi_thread")]
#[cfg(target_os = "linux")]
async fn a_bound_conversation_is_watched_paged_and_read_by_a_read_only_device() {
    let w = World::new();
    let config = w.root().join("claude");
    std::fs::create_dir_all(config.join("sessions")).unwrap();
    std::fs::create_dir_all(config.join("projects/-w")).unwrap();
    let a = w
        .source_env("A", &[("CLAUDE_CONFIG_DIR", config.to_str().unwrap())])
        .start();
    let ha = w.hub("HA", &a, &[]).start();
    let cl = client(vec![ha.device("phone", "read")]);
    let m = MachineId::from(a.machine_id());

    // The "agent" process and its own record (the session it started with).
    let mut agent = std::process::Command::new("sleep").arg("120").spawn().unwrap();
    let pid = agent.id();
    let sid = "0199a0a0-0000-7000-8000-00000000abcd";
    std::fs::write(
        config.join(format!("sessions/{pid}.json")),
        json!({"pid": pid, "sessionId": sid, "cwd": "/w", "procStart": proc_start(pid), "kind": "interactive",
               "entrypoint": "cli", "pidDomain": pid_domain(pid), "status": "idle"})
        .to_string(),
    )
    .unwrap();
    a.call(
        "fake.set_terminal",
        json!({"session": "main", "terminal_id": "term-1", "agent": "claude", "pid": pid, "status": "idle"}),
    );

    // The catalog binds the terminal before the transcript exists.
    let v = wait_catalog(&cl, m.as_str(), "bound", |v| {
        v.state.terminals().any(|t| matches!(t.chat_binding, ChatBinding::Bound { .. }))
    })
    .await;
    let t = v.state.terminals().find(|t| matches!(t.chat_binding, ChatBinding::Bound { .. })).unwrap().clone();
    let ChatBinding::Bound { conversation_id, agent: origin, session_id, .. } = &t.chat_binding else { unreachable!() };
    assert_eq!(origin.kind, "claude");
    // The agent's own session id travels with the binding (Copy Session ID).
    assert!(session_id.as_deref().is_some_and(|s| !s.is_empty()), "{:?}", t.chat_binding);
    assert_eq!(t.active_conversation_id.as_ref(), Some(conversation_id));

    let watch = cl.watch_agent(&m, conversation_id, Some(2));
    let mut ev = watch.subscribe();
    let first = tokio::time::timeout(TIMEOUT, ev.recv()).await.unwrap().unwrap();
    assert!(matches!(first, AgentWatchEvent::Snapshot { .. }), "{first:?}");
    let s = watch.state().unwrap();
    assert!(s.items().is_empty());
    // The item log: a reader that keeps its own copy starts from here.
    let (token, turns0) = watch
        .with_changes(None, |c, _| {
            assert!(c.items.is_none(), "no token: every item");
            (c.token, c.turns_version)
        })
        .unzip();
    // No record read yet: the snapshot says so (a client keeps showing that it loads, not an empty chat).
    // No terminal view is open anywhere in this test: the watch alone reads it.
    assert_eq!(s.page().index_state, yahui_protocol::agent::IndexState::Building);
    assert_eq!(s.conversation().terminal_id.as_ref(), Some(&t.id));
    assert_eq!(s.live().unwrap().activity.state.as_str(), "idle");

    // The transcript appears and grows: patches, in order.
    let file = config.join(format!("projects/-w/{sid}.jsonl"));
    let big = "y".repeat(50_000);
    record(&file, prompt("u1", "first"));
    record(&file, answer("a1", "m1", &big));
    record(&file, prompt("u2", "second"));
    record(&file, answer("a2", "m2", "two"));
    let deadline = tokio::time::Instant::now() + TIMEOUT;
    loop {
        let n = watch.state().map(|s| s.items().len()).unwrap_or(0);
        if n == 4 {
            break;
        }
        match tokio::time::timeout_at(deadline, ev.recv()).await {
            Ok(Ok(AgentWatchEvent::Closed { reason })) => panic!("closed: {reason}"),
            Ok(_) => {}
            Err(_) => panic!("timed out; have {n} items"),
        }
    }
    let s = watch.state().unwrap();
    // The patches that brought the four items name exactly them, and the turns changed.
    assert_ne!(watch.with_changes(None, |c, _| c.turns_version), turns0);
    let mut changed = watch
        .with_changes(token, |c, _| c.items.unwrap().into_iter().map(|i| i.to_string()).collect::<Vec<_>>())
        .unwrap();
    changed.sort();
    let mut all: Vec<String> = s.item_values().map(|i| i.id.to_string()).collect();
    all.sort();
    assert_eq!(changed, all);
    let kinds: Vec<&str> = s.items().iter().map(|i| i.kind()).collect();
    assert_eq!(kinds, ["user_message", "assistant_message", "user_message", "assistant_message"]);
    assert_eq!(s.turns().len(), 2);

    // A 50 000-byte answer travels by reference and reads back whole.
    let ItemBody::AssistantMessage(msg) = &s.item("m:m1").unwrap().body else { panic!() };
    let yahui_protocol::agent::Block::Text { body } = &msg.blocks[0] else { panic!() };
    let c = body.content.clone().expect("by reference");
    let bytes = watch.read_content(&c).await.unwrap();
    assert_eq!(bytes.len(), 50_000);

    // A new watch with a small first page pages backwards.
    drop(watch);
    let w2 = cl.watch_agent(&m, conversation_id, Some(2));
    let mut ev2 = w2.subscribe();
    let _ = tokio::time::timeout(TIMEOUT, ev2.recv()).await.unwrap().unwrap();
    let s = w2.state().unwrap();
    assert_eq!(s.items().len(), 2);
    assert!(s.page().has_more);
    assert_eq!(s.page().index_state, yahui_protocol::agent::IndexState::Ready, "the record is read");
    let token = w2.with_changes(None, |c, _| c.token).unwrap();
    assert_eq!(w2.load_earlier(Some(10)).await.unwrap(), 2);
    // The earlier page's items are the changes since.
    let n = w2.with_changes(Some(token), |c, _| c.items.map(|i| i.len())).unwrap();
    assert_eq!(n, Some(2));
    let again = w2.with_changes(None, |c, _| c.token).unwrap();
    assert_eq!(w2.with_changes(Some(again), |c, _| c.items.map(|i| i.len())).unwrap(), Some(0));
    let s = w2.state().unwrap();
    assert_eq!(s.items().len(), 4);
    assert!(!s.page().has_more);

    // `agent.items` passes the hub for a device that may only view: an item
    // by id, whole; ids and runs together are refused.
    let conn = cl.route_conn(&m).expect("a route to the machine");
    let generation = s.conversation().generation.clone();
    let r = conn
        .request("agent.items", json!({"machine_id": m, "conversation_id": conversation_id, "generation": generation, "ids": ["m:m2", "not-there"]}))
        .await
        .unwrap();
    assert_eq!(r["items"].as_array().map(|a| a.iter().map(|i| i["id"].clone()).collect::<Vec<_>>()), Some(vec![json!("m:m2")]));
    assert!(conn
        .request("agent.items", json!({"machine_id": m, "conversation_id": conversation_id, "generation": generation, "ids": ["m:m2"], "runs": ["w:x"]}))
        .await
        .is_err());

    // The process ends: the binding goes, the watch's live state goes.
    agent.kill().unwrap();
    agent.wait().unwrap();
    a.call("fake.set_terminal", json!({"session": "main", "terminal_id": "term-1", "agent": null}));
    wait_catalog(&cl, m.as_str(), "unbound", |v| {
        v.state.terminals().all(|t| !matches!(t.chat_binding, ChatBinding::Bound { .. }))
    })
    .await;
    let deadline = tokio::time::Instant::now() + TIMEOUT;
    while w2.state().and_then(|s| s.live().cloned()).is_some() {
        assert!(tokio::time::Instant::now() < deadline, "live state still present");
        let _ = tokio::time::timeout(std::time::Duration::from_millis(200), ev2.recv()).await;
    }
    cl.shutdown();
}

/// A Claude Code the backend does not name (the native installer's binary
/// runs under its version as its process name, which Herdr does not
/// recognise): Yahui identifies it by its own per-process record, binds it,
/// publishes the agent (`identified_by: process_proof`) and the status the
/// record states; a terminal without such evidence stays `no_agent`; when
/// the process ends, both go.
#[tokio::test(flavor = "multi_thread")]
#[cfg(target_os = "linux")]
async fn an_agent_the_backend_does_not_name_is_bound_by_its_own_record() {
    use yahui_protocol::catalog::IdentifiedBy;
    let w = World::new();
    let config = w.root().join("claude");
    std::fs::create_dir_all(config.join("sessions")).unwrap();
    let a = w.source_env("A", &[("CLAUDE_CONFIG_DIR", config.to_str().unwrap())]).start();
    let ha = w.hub("HA", &a, &[]).start();
    let cl = client(vec![ha.device("phone", "read")]);
    let m = MachineId::from(a.machine_id());

    let mut agent = std::process::Command::new("bash").args(["-c", "exec -a 2.1.332 sleep 120"]).spawn().unwrap();
    let pid = agent.id();
    a.call("fake.set_terminal", json!({"session": "main", "terminal_id": "term-1", "agent": null, "pid": pid, "status": null}));
    // No record yet: nothing is claimed.
    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    let v = wait_catalog(&cl, m.as_str(), "listed", |v| v.state.terminals().next().is_some()).await;
    assert!(v.state.terminals().all(|t| t.agent.is_none() && matches!(&t.chat_binding, ChatBinding::Unavailable { reason, .. } if reason == "no_agent")));

    let sid = "0199a0a0-0000-7000-8000-00000000beef";
    let rec = |status: &str| {
        json!({"pid": pid, "sessionId": sid, "cwd": "/w", "procStart": proc_start(pid), "kind": "interactive",
               "entrypoint": "cli", "pidDomain": pid_domain(pid), "status": status})
        .to_string()
    };
    std::fs::write(config.join(format!("sessions/{pid}.json")), rec("busy")).unwrap();
    let v = wait_catalog(&cl, m.as_str(), "bound by its record", |v| {
        v.state.terminals().any(|t| matches!(t.chat_binding, ChatBinding::Bound { .. }) && t.status.as_ref().is_some_and(|s| s.state == "working"))
    })
    .await;
    let t = v.state.terminals().find(|t| matches!(t.chat_binding, ChatBinding::Bound { .. })).unwrap();
    let ag = t.agent.as_ref().expect("agent published");
    assert_eq!((ag.kind.as_str(), &ag.identified_by), ("claude", &IdentifiedBy::ProcessProof));
    assert_eq!(t.status.as_ref().unwrap().source.as_str(), "program_reported");
    std::fs::write(config.join(format!("sessions/{pid}.json")), rec("waiting")).unwrap();
    wait_catalog(&cl, m.as_str(), "blocked", |v| v.state.terminals().any(|t| t.status.as_ref().is_some_and(|s| s.state == "blocked"))).await;

    agent.kill().unwrap();
    agent.wait().unwrap();
    wait_catalog(&cl, m.as_str(), "gone", |v| {
        v.state.terminals().all(|t| t.agent.is_none() && !matches!(t.chat_binding, ChatBinding::Bound { .. }))
    })
    .await;
    cl.shutdown();
}

/// Retry on a gap (`agent.reread`, 03.03 §8): a record line that does not
/// parse is a gap; reading again while it still fails keeps it and says why;
/// once the line is corrected in place (past the first 4 KiB, so following
/// does not see it), reading again replaces the gap with the record's item.
/// A device that may only view may ask (it types nothing).
#[tokio::test(flavor = "multi_thread")]
#[cfg(target_os = "linux")]
async fn retry_on_a_gap_reads_the_record_again() {
    use yahui_protocol::agent::{ConversationState, RereadOutcome, RereadReason, AGENT_REREAD};
    let w = World::new();
    let config = w.root().join("claude");
    std::fs::create_dir_all(config.join("sessions")).unwrap();
    std::fs::create_dir_all(config.join("projects/-w")).unwrap();
    let a = w
        .source_env("A", &[("CLAUDE_CONFIG_DIR", config.to_str().unwrap())])
        .start();
    let ha = w.hub("HA", &a, &[]).start();
    let cl = client(vec![ha.device("phone", "read")]);
    let m = MachineId::from(a.machine_id());

    let mut agent = std::process::Command::new("sleep").arg("120").spawn().unwrap();
    let pid = agent.id();
    let sid = "0199a0a0-0000-7000-8000-00000000cafe";
    std::fs::write(
        config.join(format!("sessions/{pid}.json")),
        json!({"pid": pid, "sessionId": sid, "cwd": "/w", "procStart": proc_start(pid), "kind": "interactive",
               "entrypoint": "cli", "pidDomain": pid_domain(pid), "status": "idle"})
        .to_string(),
    )
    .unwrap();
    // The record: a long first prompt, a damaged line, an answer.
    let file = config.join(format!("projects/-w/{sid}.jsonl"));
    let first = format!("{}\n", prompt("u1", &format!("first {}", "z".repeat(5000))));
    let good = prompt("u2", "second").to_string();
    let bad = format!("#{}\n", &good[1..]);
    std::fs::write(&file, format!("{first}{bad}{}\n", answer("a2", "m2", "two"))).unwrap();
    a.call(
        "fake.set_terminal",
        json!({"session": "main", "terminal_id": "term-1", "agent": "claude", "pid": pid, "status": "idle"}),
    );
    let v = wait_catalog(&cl, m.as_str(), "bound", |v| {
        v.state.terminals().any(|t| matches!(t.chat_binding, ChatBinding::Bound { .. }))
    })
    .await;
    let t = v.state.terminals().find(|t| matches!(t.chat_binding, ChatBinding::Bound { .. })).unwrap().clone();
    let ChatBinding::Bound { conversation_id, .. } = &t.chat_binding else { unreachable!() };

    let watch = cl.watch_agent(&m, conversation_id, None);
    let mut ev = watch.subscribe();
    let gap_of = |s: &ConversationState| {
        s.items().iter().find_map(|i| match &i.body {
            ItemBody::Gap(g) => Some((i.id.clone(), g.clone())),
            _ => None,
        })
    };
    let has_second = |s: &ConversationState| {
        s.items().iter().any(|i| matches!(&i.body, ItemBody::UserMessage(_)) && serde_json::to_string(&i.body).unwrap().contains("\"second\""))
    };
    let deadline = tokio::time::Instant::now() + TIMEOUT;
    let (gap_id, gap) = loop {
        if let Some(s) = watch.state() {
            if let (Some(g), 3) = (gap_of(&s), s.items().len()) {
                break g;
            }
        }
        match tokio::time::timeout_at(deadline, ev.recv()).await {
            Ok(Ok(AgentWatchEvent::Closed { reason })) => panic!("closed: {reason}"),
            Ok(_) => {}
            Err(_) => panic!("timed out waiting for the gap: {:?}", watch.state().map(|s| s.items().len())),
        }
    };
    assert_eq!(gap.retryable, Some(true));
    let s = watch.state().unwrap();
    assert!(!has_second(&s));
    // The capability, kept for a device that may only view.
    assert!(s.capabilities().allows(AGENT_REREAD), "{:?}", s.capabilities());
    let before = s.conversation().generation.clone();

    // Still damaged: nothing changes, and the result says why.
    let r = watch.reread(&gap_id).await.unwrap();
    assert_eq!(r.outcome, RereadOutcome::NotRecovered);
    assert_eq!(r.reason, Some(RereadReason::StillUnreadable));
    assert_eq!(r.generation, before);
    assert!(watch.state().as_ref().and_then(gap_of).is_some());
    // An item that is not a gap.
    let r = watch.reread(&"m:m2".into()).await.unwrap();
    assert_eq!(r.reason, Some(RereadReason::GapGone));

    // Corrected in place: reading again replaces the gap with the prompt.
    {
        use std::io::{Seek, SeekFrom};
        let mut f = std::fs::OpenOptions::new().write(true).open(&file).unwrap();
        f.seek(SeekFrom::Start(first.len() as u64)).unwrap();
        f.write_all(b"{").unwrap();
    }
    let r = watch.reread(&gap_id).await.unwrap();
    assert_eq!(r.outcome, RereadOutcome::Recovered, "{r:?}");
    assert_ne!(r.generation, before);
    let deadline = tokio::time::Instant::now() + TIMEOUT;
    loop {
        if let Some(s) = watch.state() {
            if s.conversation().generation == r.generation && gap_of(&s).is_none() && has_second(&s) {
                break;
            }
        }
        match tokio::time::timeout_at(deadline, ev.recv()).await {
            Ok(Ok(AgentWatchEvent::Closed { reason })) => panic!("closed: {reason}"),
            Ok(_) => {}
            Err(_) => panic!("timed out waiting for the recovered items"),
        }
    }
    agent.kill().unwrap();
    agent.wait().unwrap();
    cl.shutdown();
}

