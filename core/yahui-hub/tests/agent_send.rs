//! Sending to an agent (prompt, stop) through a real hub with the fake
//! backend (runs by default; the Herdr version is
//! yahui-cli/tests/live_agent.rs).
//!
//! Real: source daemon (binding, fresh proof, capabilities, write gate,
//! journal, restart rules), hub (routing, control permission), client
//! library (outbox, receipts, follow). Simulated: the agent (a `sleep` with
//! the per-process record a Claude Code process writes, and transcript
//! records this test appends) and the terminal (the fake backend logs what
//! would have been typed: `fake.input_log`).

mod common;

use common::*;
use serde_json::{json, Value};
use std::io::Write;
use std::path::Path;
use std::time::Duration;
use yahui_client::{AgentWatch, AgentWatchEvent, SendError, SubmitError};
use yahui_protocol::agent::{
    AgentIntent, AgentTarget, ChatBinding, ConversationState, Delivery, PromptSubmit, Receipt, UnavailableReason,
    AuthStatus, AGENT_EDIT_QUEUED, AGENT_INTERRUPT, AGENT_STEER, PROMPT_SUBMIT,
};
use yahui_protocol::catalog::WriteGate;
use yahui_protocol::command::CommandState;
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

/// A fake agent process and the record Claude Code writes for itself.
fn start_agent(config: &Path, sid: &str) -> std::process::Child {
    let agent = std::process::Command::new("sleep").arg("300").spawn().unwrap();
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
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(path).unwrap();
    writeln!(f, "{v}").unwrap();
}

fn user(uuid: &str, text: &str) -> Value {
    json!({"type":"user","uuid":uuid,"parentUuid":null,"sessionId":"s","timestamp":"2026-01-01T00:00:00Z","cwd":"/w",
           "origin":{"kind":"human"},"message":{"role":"user","content":text}})
}

async fn until(w: &AgentWatch, what: &str, f: impl Fn(&ConversationState) -> bool) -> ConversationState {
    until_within(w, what, TIMEOUT, f).await
}

async fn until_within(w: &AgentWatch, what: &str, within: Duration, f: impl Fn(&ConversationState) -> bool) -> ConversationState {
    let mut ev = w.subscribe();
    let deadline = tokio::time::Instant::now() + within;
    loop {
        if let Some(s) = w.state() {
            if f(&s) {
                return s;
            }
        }
        match tokio::time::timeout_at(deadline, ev.recv()).await {
            Ok(Ok(AgentWatchEvent::Closed { reason })) => panic!("{what}: closed: {reason}"),
            Ok(_) => {}
            Err(_) => panic!("{what}: timed out; capabilities {:?}", w.state().map(|s| s.capabilities().clone())),
        }
    }
}

async fn until_outbox(w: &AgentWatch, what: &str, f: impl Fn(&AgentWatch) -> bool) {
    let mut ev = w.subscribe();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(40);
    while !f(w) {
        if tokio::time::timeout_at(deadline, ev.recv()).await.is_err() {
            panic!("{what}: timed out; outbox {:?}", w.outbox());
        }
    }
}

fn input_log(a: &Src) -> Vec<Value> {
    a.call("fake.input_log", json!({})).as_array().cloned().unwrap_or_default()
}

fn reason(r: &Receipt) -> &str {
    match r {
        Receipt::Refused { reason, .. } => reason,
        other => panic!("not refused: {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
#[cfg(target_os = "linux")]
async fn prompts_and_stops_reach_the_terminal_with_receipts_and_an_outbox() {
    let w = World::new();
    let config = w.root().join("claude");
    std::fs::create_dir_all(config.join("sessions")).unwrap();
    std::fs::create_dir_all(config.join("projects/-w")).unwrap();
    let mut a = w.source_env("A", &[("CLAUDE_CONFIG_DIR", config.to_str().unwrap())]).start();
    let ha = w.hub("HA", &a, &[]).start();
    let ctl = client(vec![ha.device("laptop", "control")]);
    let ro = client(vec![ha.device("phone", "read")]);
    let m = MachineId::from(a.machine_id());

    let sid = "0199a0a0-0000-7000-8000-00000000abcd";
    let mut agent = start_agent(&config, sid);
    a.call(
        "fake.set_terminal",
        json!({"session": "main", "terminal_id": "term-1", "agent": "claude", "pid": agent.id(), "status": "idle"}),
    );
    // Claude Code's screen with its empty input box (constructed in the
    // 2.1.332 layout): the source reads it before typing.
    let rule = "─".repeat(60);
    a.call("fake.set_screen", json!({"session": "main", "terminal_id": "term-1", "text": format!("\n{rule}\n❯ \n{rule}\n  ⏸ manual mode on · ? for shortcuts\n")}));
    let v = wait_catalog(&ctl, m.as_str(), "bound", |v| {
        v.state.terminals().any(|t| matches!(t.chat_binding, ChatBinding::Bound { .. }))
    })
    .await;
    let t = v.state.terminals().find(|t| matches!(t.chat_binding, ChatBinding::Bound { .. })).unwrap().clone();
    let ChatBinding::Bound { conversation_id, token, .. } = t.chat_binding.clone() else { unreachable!() };
    let file = config.join(format!("projects/-w/{sid}.jsonl"));

    // Capabilities: a control device may prompt (the agent is idle: nothing
    // to stop); a read device sees view_only for both; attachments offered.
    let cw = ctl.watch_agent(&m, &conversation_id, None);
    let s = until(&cw, "control caps", |s| s.capabilities().allows(PROMPT_SUBMIT)).await;
    assert_eq!(s.capabilities().reason(AGENT_INTERRUPT), Some(UnavailableReason::NotWorking));
    assert!(s.capabilities().attachments.is_some());
    let rw = ro.watch_agent(&m, &conversation_id, None);
    let s = until(&rw, "read caps", |s| s.capabilities().reason(PROMPT_SUBMIT).is_some()).await;
    assert_eq!(s.capabilities().reason(PROMPT_SUBMIT), Some(UnavailableReason::ViewOnly));
    assert_eq!(s.capabilities().reason(AGENT_INTERRUPT), Some(UnavailableReason::ViewOnly));

    // A read device is refused by the hub: nothing recorded, nothing typed.
    match rw.send_prompt("hello", TIMEOUT).await {
        Err(SendError::Submit(SubmitError::Refused(e))) => assert_eq!(e.code().as_deref(), Some("forbidden")),
        other => panic!("read device: {other:?}"),
    }
    assert!(rw.outbox().is_empty());
    assert!(input_log(&a).is_empty());

    // A prompt from the control device: typed exactly (multi-line,
    // non-ASCII), bracketed paste then Enter.
    let text = "line one\nline two · 中文 ✓\n\tend";
    let sent = cw.send_prompt(text, TIMEOUT).await.unwrap();
    assert_eq!(sent.receipt, Receipt::Delivered, "{sent:?}");
    let log = input_log(&a);
    assert_eq!(log.len(), 1);
    assert_eq!(log[0]["kind"], "prompt");
    assert_eq!(log[0]["text"], text);
    assert_eq!(log[0]["bytes"], format!("\x1b[200~{text}\x1b[201~\r"));
    // Delivered, not yet shown: the outbox holds it until the record does.
    assert_eq!(cw.outbox().len(), 1);
    assert_eq!(cw.outbox()[0].receipt(), Receipt::Delivered);
    record(&file, user("u1", text));
    until_outbox(&cw, "shown", |w| w.outbox().is_empty()).await;
    assert_eq!(cw.shown(&sent.command_id).map(|i| i.to_string()), Some("u:u1".into()));

    // Refusals: nothing typed, the reason says why.
    for (bad, why) in [("a\x1b[201~b", "control_characters"), ("  ", "empty_text")] {
        let r = cw.send_prompt(bad, TIMEOUT).await.unwrap();
        assert_eq!(reason(&r.receipt), why, "{bad:?}");
        cw.dismiss(&r.command_id);
    }
    let r = cw.stop(TIMEOUT).await.unwrap();
    assert_eq!(reason(&r.receipt), "not_working");
    cw.dismiss(&r.command_id);
    assert_eq!(input_log(&a).len(), 1);

    // Working: both offered; a stop is the agent's key, once; the entry
    // stays until the agent is no longer working.
    a.call("fake.set_terminal", json!({"session": "main", "terminal_id": "term-1", "status": "working"}));
    until(&cw, "working caps", |s| s.capabilities().allows(AGENT_INTERRUPT)).await;
    let stop = cw.stop(TIMEOUT).await.unwrap();
    assert_eq!(stop.receipt, Receipt::Delivered);
    let log = input_log(&a);
    assert_eq!((log[1]["kind"].as_str(), log[1]["key"].as_str(), log[1]["bytes"].as_str()), (Some("key"), Some("esc"), Some("\u{1b}")));
    assert_eq!(cw.outbox().len(), 1);
    a.call("fake.set_terminal", json!({"session": "main", "terminal_id": "term-1", "status": "idle"}));
    until_outbox(&cw, "stopped", |w| w.outbox().is_empty()).await;

    // In a dialog: refused before anything is typed.
    a.call("fake.set_terminal", json!({"session": "main", "terminal_id": "term-1", "status": "blocked"}));
    until(&cw, "blocked caps", |s| s.capabilities().reason(PROMPT_SUBMIT) == Some(UnavailableReason::AtTerminalPrompt)).await;
    let r = cw.send_prompt("yes please", TIMEOUT).await.unwrap();
    // The screen shows the empty box (no dialog read): the backend's own
    // prompt refuses the blocked agent before it writes, as Herdr's does.
    assert_eq!(reason(&r.receipt), "at_terminal_prompt");
    cw.dismiss(&r.command_id);
    a.call("fake.set_terminal", json!({"session": "main", "terminal_id": "term-1", "status": "idle"}));
    until(&cw, "idle again", |s| s.capabilities().allows(PROMPT_SUBMIT)).await;
    assert_eq!(input_log(&a).len(), 2);

    // A slash command is typed as written (as in the terminal). The agent
    // records no user message for it, and many commands record nothing at
    // all: the entry leaves the outbox once delivered (03.03 §9). The
    // agent's own record of the command comes later as its command row,
    // with no entry left to settle into it.
    let r = cw.send_prompt("/clear", TIMEOUT).await.unwrap();
    assert_eq!(r.receipt, Receipt::Delivered, "{r:?}");
    assert_eq!(input_log(&a)[2]["text"], "/clear");
    assert!(cw.outbox().is_empty(), "delivered: it left at once: {:?}", cw.outbox());
    record(&file, user("c1", "<command-name>/clear</command-name>\n<command-message>clear</command-message>\n<command-args></command-args>"));
    until(&cw, "command row", |s| s.item("c:c1").is_some()).await;
    assert!(cw.outbox().is_empty());
    assert_eq!(cw.shown(&r.command_id), None);
    assert_eq!(input_log(&a).len(), 3);

    // An unknown outcome: the terminal takes the input but the answer never
    // comes (held), and the source is cut. The record ends outcome_unknown
    // at the restart, the terminal stays held (cleaning) until the user
    // resolves it, and nothing is resent.
    a.call("fake.hold", json!({"kind": "agent.input"}));
    let held = cw.send_prompt("held message", Duration::from_secs(3)).await.unwrap();
    assert_eq!(held.receipt, Receipt::Pending);
    assert_eq!(held.command.as_ref().map(|c| c.state.clone()), Some(CommandState::Dispatching));
    a.kill();
    a.restart();
    until_outbox(&cw, "unknown", |w| w.outbox().first().is_some_and(|e| e.is_unknown())).await;
    wait_catalog(&ctl, m.as_str(), "cleaning", |v| v.state.terminals().any(|t| t.write_gate == WriteGate::Cleaning)).await;
    until(&cw, "held caps", |s| s.capabilities().reason(PROMPT_SUBMIT) == Some(UnavailableReason::OutcomeUnknown)).await;
    let r = cw.send_prompt("another", TIMEOUT).await.unwrap();
    assert_eq!(reason(&r.receipt), "outcome_unknown");
    cw.dismiss(&r.command_id);
    // The same text in the record does not settle it; the user resolves.
    record(&file, user("u2", "held message"));
    until(&cw, "u2 seen", |s| s.item("u:u2").is_some()).await;
    assert!(cw.outbox().first().is_some_and(|e| e.is_unknown()));
    let rec = cw.check(&held.command_id).await.unwrap();
    assert_eq!(rec.state, CommandState::OutcomeUnknown);
    let rec = cw.resolve(&held.command_id).await.unwrap();
    assert_eq!(rec.state, CommandState::OutcomeUnknown, "the fact stays");
    assert!(rec.resolved_at.is_some());
    assert!(cw.outbox().is_empty());
    until(&cw, "free again", |s| s.capabilities().allows(PROMPT_SUBMIT)).await;
    assert_eq!(input_log(&a).iter().filter(|e| e["text"] == "held message").count(), 1, "never resent");

    // A stale binding: the agent restarts. Sent at once with the old
    // binding (before the binder noticed), the fresh proof refuses it.
    let old = AgentTarget { conversation_id: conversation_id.clone(), binding_token: token.clone(), runtime_epoch: None };
    agent.kill().unwrap();
    agent.wait().unwrap();
    let mut agent2 = start_agent(&config, "0199a0a0-0000-7000-8000-00000000beef");
    a.call("fake.set_terminal", json!({"session": "main", "terminal_id": "term-1", "pid": agent2.id()}));
    let intent = AgentIntent::Prompt(PromptSubmit { text: "to the old process".into(), attachments: vec![], delivery: None, force: false });
    let p = intent.to_submit(m.clone(), yahui_client::new_command_id(), t.id.clone(), &old);
    let out = ctl.submit_params(p, TIMEOUT).await.unwrap();
    assert_eq!(out.command.state, CommandState::Failed);
    assert_eq!(Receipt::of(&out.command), Receipt::Refused { reason: "binding_changed".into(), message: out.command.error.clone().unwrap().message, overridable: false, diagnosis: None });
    // Later, with the new binding published, the old token is refused too.
    wait_catalog(&ctl, m.as_str(), "rebound", |v| {
        v.state.terminals().any(|t| matches!(&t.chat_binding, ChatBinding::Bound { token: tk, .. } if *tk != token))
    })
    .await;
    let p = intent.to_submit(m.clone(), yahui_client::new_command_id(), t.id.clone(), &old);
    let out = ctl.submit_params(p, TIMEOUT).await.unwrap();
    assert_eq!(out.command.error.as_ref().unwrap().code.as_str(), "binding_changed");
    assert!(!input_log(&a).iter().any(|e| e["text"] == "to the old process"));

    agent2.kill().unwrap();
    let _ = agent2.wait();
    ctl.shutdown();
    ro.shutdown();
}

fn opencode_screen(name: &str) -> String {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../yahui-agents/tests/fixtures/screens/opencode").join(format!("{name}.txt"));
    std::fs::read_to_string(p).unwrap()
}

/// opencode: the session Herdr's integration reports, read from opencode's
/// database (constructed with the observed tables); a stop is Esc twice; on
/// the home screen (after `/new`) nothing is typed.
#[tokio::test(flavor = "multi_thread")]
#[cfg(target_os = "linux")]
async fn opencode_reported_session_two_esc_stop_and_home_refusal() {
    let w = World::new();
    let data = w.root().join("xdg");
    std::fs::create_dir_all(data.join("opencode")).unwrap();
    let db = rusqlite::Connection::open(data.join("opencode/opencode.db")).unwrap();
    db.execute_batch(
        "PRAGMA journal_mode=WAL;
         CREATE TABLE session_v2 (id text PRIMARY KEY, project_id text NOT NULL, parent_id text, fork_session_id text, slug text NOT NULL,
           directory text NOT NULL, title text, version text NOT NULL, cost real DEFAULT 0 NOT NULL, tokens_input integer DEFAULT 0 NOT NULL,
           tokens_output integer DEFAULT 0 NOT NULL, tokens_reasoning integer DEFAULT 0 NOT NULL, tokens_cache_read integer DEFAULT 0 NOT NULL,
           tokens_cache_write integer DEFAULT 0 NOT NULL, revert text, agent text, model text, time_created integer NOT NULL,
           time_updated integer NOT NULL, time_archived integer);
         CREATE TABLE session_message (id text PRIMARY KEY, session_id text NOT NULL, type text NOT NULL, seq integer NOT NULL,
           time_created integer NOT NULL, time_updated integer NOT NULL, data text NOT NULL);
         CREATE TABLE session_part (message_id text NOT NULL, session_id text NOT NULL, ordinal integer NOT NULL, type text NOT NULL,
           call_id text, time_created integer NOT NULL, time_updated integer NOT NULL, data text NOT NULL, PRIMARY KEY(message_id, ordinal));
         INSERT INTO session_v2 (id, project_id, slug, directory, title, version, time_created, time_updated)
           VALUES ('ses_one', 'p', 's', '/w', 'One', '2.4.2', 1, 1);
         INSERT INTO session_message VALUES ('msg_u1', 'ses_one', 'user', 4, 2, 2, '{\"text\":\"first\",\"time\":{\"created\":2}}');",
    )
    .unwrap();
    let a = w.source_env("A", &[("XDG_DATA_HOME", data.to_str().unwrap())]).start();
    let ha = w.hub("HA", &a, &[]).start();
    let ctl = client(vec![ha.device("laptop", "control")]);
    let m = MachineId::from(a.machine_id());
    let mut agent = std::process::Command::new("sleep").arg("300").spawn().unwrap();
    a.call(
        "fake.set_terminal",
        json!({"session": "main", "terminal_id": "term-1", "agent": "opencode", "pid": agent.id(), "status": "idle",
               "reported": {"agent": "opencode", "kind": "id", "value": "ses_one"}}),
    );
    a.call("fake.set_screen", json!({"session": "main", "terminal_id": "term-1", "text": opencode_screen("idle-empty")}));
    let v = wait_catalog(&ctl, m.as_str(), "bound", |v| v.state.terminals().any(|t| matches!(t.chat_binding, ChatBinding::Bound { .. }))).await;
    let t = v.state.terminals().find(|t| matches!(t.chat_binding, ChatBinding::Bound { .. })).unwrap().clone();
    let ChatBinding::Bound { conversation_id, .. } = t.chat_binding.clone() else { unreachable!() };
    let cw = ctl.watch_agent(&m, &conversation_id, None);
    until(&cw, "read from the database", |s| s.items().iter().any(|i| i.id.as_str() == "u:msg_u1") && s.capabilities().allows(PROMPT_SUBMIT)).await;

    let sent = cw.send_prompt("hello", TIMEOUT).await.unwrap();
    assert_eq!(sent.receipt, Receipt::Delivered, "{sent:?}");
    cw.dismiss(&sent.command_id);

    // Working: one stop presses Esc twice (the first only arms opencode's
    // interrupt).
    a.call("fake.set_terminal", json!({"session": "main", "terminal_id": "term-1", "status": "working"}));
    until(&cw, "working caps", |s| s.capabilities().allows(AGENT_INTERRUPT)).await;
    let n = input_log(&a).len();
    let stop = cw.stop(TIMEOUT).await.unwrap();
    assert_eq!(stop.receipt, Receipt::Delivered);
    let keys: Vec<Value> = input_log(&a)[n..].to_vec();
    assert_eq!(keys.iter().map(|k| k["key"].as_str()).collect::<Vec<_>>(), vec![Some("esc"), Some("esc")], "{keys:?}");
    a.call("fake.set_terminal", json!({"session": "main", "terminal_id": "term-1", "status": "idle"}));
    cw.dismiss(&stop.command_id);

    // The home screen after `/new`: Herdr still names the old session, the
    // screen shows none: refused, nothing typed.
    a.call("fake.set_screen", json!({"session": "main", "terminal_id": "term-1", "text": opencode_screen("home")}));
    let n = input_log(&a).len();
    let r = cw.send_prompt("to nowhere", TIMEOUT).await.unwrap();
    assert_eq!(reason(&r.receipt), "session_unclear");
    assert_eq!(input_log(&a).len(), n);

    // Another session picked in the terminal: Herdr reports it, the chat
    // stays on the first one: a send is refused at once with nothing typed,
    // and sending is off once the settled binding is probed again.
    db.execute_batch("INSERT INTO session_v2 (id, project_id, slug, directory, title, version, time_created, time_updated) VALUES ('ses_two', 'p', 's', '/w', 'Two', '2.4.2', 5, 5);").unwrap();
    a.call("fake.set_screen", json!({"session": "main", "terminal_id": "term-1", "text": opencode_screen("idle-empty")}));
    a.call("fake.set_terminal", json!({"session": "main", "terminal_id": "term-1", "reported": {"agent": "opencode", "kind": "id", "value": "ses_two"}}));
    let n = input_log(&a).len();
    let r = cw.send_prompt("to the first one", TIMEOUT).await.unwrap();
    assert_eq!(reason(&r.receipt), "session_moved");
    assert_eq!(input_log(&a).len(), n);
    until_within(&cw, "moved", SETTLED_RECHECK, |s| s.capabilities().reason(PROMPT_SUBMIT) == Some(UnavailableReason::SessionMoved)).await;

    agent.kill().unwrap();
    let _ = agent.wait();
    ctl.shutdown();
}

fn agy_screen(name: &str) -> String {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../yahui-agents/tests/fixtures/screens/agy").join(format!("{name}.txt"));
    std::fs::read_to_string(p).unwrap()
}

/// Antigravity CLI: bound with nothing installed by the presence lock the
/// agy process holds (the fake agent: a shell named `agy` holding the lock
/// open, which moves it to another conversation on SIGUSR1, as agy does on
/// `/new`), read from the plain transcript, sent to (a bare command gets
/// the trailing space that closes agy's slash menu), stopped with one Esc,
/// and refused once the lock names another conversation.
#[tokio::test(flavor = "multi_thread")]
#[cfg(target_os = "linux")]
async fn agy_presence_lock_binds_sends_and_follows_moves() {
    use std::os::unix::process::CommandExt as _;
    let w = World::new();
    let home = w.root().join("agyhome");
    let app = home.join(".gemini/antigravity-cli");
    let (one, two) = ("11111111-2222-4333-8444-555555555555", "66666666-7777-4888-8999-000000000000");
    std::fs::create_dir_all(app.join("presence")).unwrap();
    let logs = app.join("brain").join(one).join(".system_generated/logs");
    std::fs::create_dir_all(&logs).unwrap();
    record(
        &logs.join("transcript_full.jsonl"),
        json!({"step_index": 0, "source": "USER_EXPLICIT", "type": "USER_INPUT", "status": "DONE", "created_at": "2026-01-02T03:04:05Z",
               "content": "<USER_REQUEST>\nfirst\n</USER_REQUEST>\n<ADDITIONAL_METADATA>\nx\n</ADDITIONAL_METADATA>"}),
    );
    record(
        &logs.join("transcript_full.jsonl"),
        json!({"step_index": 1, "source": "MODEL", "type": "PLANNER_RESPONSE", "status": "DONE", "created_at": "2026-01-02T03:04:06Z", "content": "ok"}),
    );
    let (lock1, lock2) = (app.join(format!("presence/{one}.lock")), app.join(format!("presence/{two}.lock")));
    let a = w.source_env("A", &[("HOME", home.to_str().unwrap())]).start();
    let ha = w.hub("HA", &a, &[]).start();
    let ctl = client(vec![ha.device("laptop", "control")]);
    let m = MachineId::from(a.machine_id());
    // argv0 `agy`; fd 7 is the held lock; SIGUSR1 moves it to the second one.
    let mut agent = std::process::Command::new("bash")
        .arg0("agy")
        .args(["-c", "exec 7<>\"$1\"; trap 'exec 7<>\"$2\"' USR1; while :; do sleep 0.1; done", "agy"])
        .arg(&lock1)
        .arg(&lock2)
        .spawn()
        .unwrap();
    a.call("fake.set_terminal", json!({"session": "main", "terminal_id": "term-1", "agent": "agy", "pid": agent.id(), "status": "idle"}));
    a.call("fake.set_screen", json!({"session": "main", "terminal_id": "term-1", "text": agy_screen("idle-empty")}));
    let v = wait_catalog(&ctl, m.as_str(), "bound", |v| v.state.terminals().any(|t| matches!(t.chat_binding, ChatBinding::Bound { .. }))).await;
    let t = v.state.terminals().find(|t| matches!(t.chat_binding, ChatBinding::Bound { .. })).unwrap().clone();
    let ChatBinding::Bound { conversation_id, agent: origin, .. } = t.chat_binding.clone() else { unreachable!() };
    assert_eq!(origin.kind, "agy");
    let cw = ctl.watch_agent(&m, &conversation_id, None);
    until(&cw, "read from the transcript", |s| s.item("u:0").is_some() && s.capabilities().allows(PROMPT_SUBMIT)).await;

    let sent = cw.send_prompt("hello\n二", TIMEOUT).await.unwrap();
    assert_eq!(sent.receipt, Receipt::Delivered, "{sent:?}");
    cw.dismiss(&sent.command_id);
    let sent = cw.send_prompt("/help", TIMEOUT).await.unwrap();
    assert_eq!(sent.receipt, Receipt::Delivered, "{sent:?}");
    cw.dismiss(&sent.command_id);
    let texts: Vec<String> = input_log(&a).iter().filter_map(|e| e["text"].as_str().map(str::to_owned)).collect();
    assert_eq!(texts, vec!["hello\n二".to_owned(), "/help ".to_owned()]);

    // A dialog Herdr reports as `done` (agy's file dialogs): nothing typed.
    a.call("fake.set_terminal", json!({"session": "main", "terminal_id": "term-1", "status": "done"}));
    a.call("fake.set_screen", json!({"session": "main", "terminal_id": "term-1", "text": agy_screen("permission-create")}));
    let n = input_log(&a).len();
    let r = cw.send_prompt("into the dialog", TIMEOUT).await.unwrap();
    assert_eq!(reason(&r.receipt), "request_pending");
    assert_eq!(input_log(&a).len(), n);
    a.call("fake.set_screen", json!({"session": "main", "terminal_id": "term-1", "text": agy_screen("idle-empty")}));

    // Working: one Esc.
    a.call("fake.set_terminal", json!({"session": "main", "terminal_id": "term-1", "status": "working"}));
    until(&cw, "working caps", |s| s.capabilities().allows(AGENT_INTERRUPT)).await;
    let n = input_log(&a).len();
    let stop = cw.stop(TIMEOUT).await.unwrap();
    assert_eq!(stop.receipt, Receipt::Delivered);
    let keys: Vec<Value> = input_log(&a)[n..].to_vec();
    assert_eq!(keys.iter().map(|k| k["key"].as_str()).collect::<Vec<_>>(), vec![Some("esc")], "{keys:?}");
    a.call("fake.set_terminal", json!({"session": "main", "terminal_id": "term-1", "status": "idle"}));
    cw.dismiss(&stop.command_id);

    // `/new` in the terminal: the lock names another conversation; the
    // chat stays on the first one: a send is refused at once with nothing
    // typed, and sending is off once the settled binding is probed again.
    nix_kill(agent.id(), "USR1");
    let fd7 = format!("/proc/{}/fd/7", agent.id());
    let lock_by = tokio::time::Instant::now() + TIMEOUT;
    while !std::fs::read_link(&fd7).is_ok_and(|p| p.ends_with(format!("presence/{two}.lock"))) {
        assert!(tokio::time::Instant::now() < lock_by, "the fake agent did not take the second lock");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let n = input_log(&a).len();
    let r = cw.send_prompt("to the other one", TIMEOUT).await.unwrap();
    assert_eq!(reason(&r.receipt), "session_moved");
    assert_eq!(input_log(&a).len(), n);
    until_within(&cw, "moved", SETTLED_RECHECK, |s| s.capabilities().reason(PROMPT_SUBMIT) == Some(UnavailableReason::SessionMoved)).await;

    agent.kill().unwrap();
    let _ = agent.wait();
    ctl.shutdown();
}

/// A message sent while agy works (observed shapes): agy
/// holds it ("▸ … (alt+m to send immediately)"): the outbox entry reads
/// Queued; `agent.steer` presses alt+m once (only while the screen shows a
/// held message); the entry reads Steer while agy shows it on its way
/// ("⎿  Sending to agent..."), and settles when the transcript records it
/// mid-turn.
#[tokio::test(flavor = "multi_thread")]
#[cfg(target_os = "linux")]
async fn agy_held_message_is_queued_then_steered_then_settled() {
    use std::os::unix::process::CommandExt as _;
    let w = World::new();
    let home = w.root().join("agyhome");
    let app = home.join(".gemini/antigravity-cli");
    let one = "11111111-2222-4333-8444-555555555555";
    std::fs::create_dir_all(app.join("presence")).unwrap();
    let logs = app.join("brain").join(one).join(".system_generated/logs");
    std::fs::create_dir_all(&logs).unwrap();
    let file = logs.join("transcript_full.jsonl");
    let prompt = |step: u64, text: &str| {
        json!({"step_index": step, "source": "USER_EXPLICIT", "type": "USER_INPUT", "status": "DONE", "created_at": "2026-01-02T03:04:05Z",
               "content": format!("<USER_REQUEST>\n{text}\n</USER_REQUEST>\n<ADDITIONAL_METADATA>\nx\n</ADDITIONAL_METADATA>")})
    };
    record(&file, prompt(0, "first"));
    record(
        &file,
        json!({"step_index": 1, "source": "MODEL", "type": "PLANNER_RESPONSE", "status": "DONE", "created_at": "2026-01-02T03:04:06Z",
               "tool_calls": [{"name": "run_command", "args": {"CommandLine": "make build"}}]}),
    );
    let lock = app.join(format!("presence/{one}.lock"));
    let a = w.source_env("A", &[("HOME", home.to_str().unwrap())]).start();
    let ha = w.hub("HA", &a, &[]).start();
    let ctl = client(vec![ha.device("laptop", "control")]);
    let m = MachineId::from(a.machine_id());
    let mut agent = std::process::Command::new("bash")
        .arg0("agy")
        .args(["-c", "exec 7<>\"$1\"; while :; do sleep 0.1; done", "agy"])
        .arg(&lock)
        .spawn()
        .unwrap();
    a.call("fake.set_terminal", json!({"session": "main", "terminal_id": "term-1", "agent": "agy", "pid": agent.id(), "status": "working"}));
    a.call("fake.set_screen", json!({"session": "main", "terminal_id": "term-1", "text": agy_screen("working")}));
    let v = wait_catalog(&ctl, m.as_str(), "bound", |v| v.state.terminals().any(|t| matches!(t.chat_binding, ChatBinding::Bound { .. }))).await;
    let t = v.state.terminals().find(|t| matches!(t.chat_binding, ChatBinding::Bound { .. })).unwrap().clone();
    let ChatBinding::Bound { conversation_id, .. } = t.chat_binding.clone() else { unreachable!() };
    let cw = ctl.watch_agent(&m, &conversation_id, None);
    until(&cw, "working", |s| s.item("u:0").is_some() && s.capabilities().allows(PROMPT_SUBMIT) && s.capabilities().allows(AGENT_STEER)).await;

    // Nothing held yet: the steer key is not pressed.
    let n = input_log(&a).len();
    let r = cw.steer(TIMEOUT).await.unwrap();
    assert_eq!(reason(&r.receipt), "nothing_held");
    assert_eq!(input_log(&a).len(), n);
    cw.dismiss(&r.command_id);

    let text = "Please also list the largest file.";
    let sent = cw.send_prompt(text, TIMEOUT).await.unwrap();
    assert_eq!(sent.receipt, Receipt::Delivered, "{sent:?}");
    // agy holds it.
    a.call("fake.set_screen", json!({"session": "main", "terminal_id": "term-1", "text": agy_screen("queued")}));
    let id = sent.command_id.clone();
    until_outbox(&cw, "queued", |w| w.outbox().iter().any(|e| e.command_id == id && e.queue == Some(Delivery::Queued))).await;
    until(&cw, "held in live", |s| s.live().is_some_and(|l| l.queue.len() == 1)).await;

    let n = input_log(&a).len();
    let st = cw.steer(TIMEOUT).await.unwrap();
    assert_eq!(st.receipt, Receipt::Delivered, "{st:?}");
    let keys: Vec<Value> = input_log(&a)[n..].to_vec();
    assert_eq!(keys.iter().map(|k| k["key"].as_str()).collect::<Vec<_>>(), vec![Some("alt+m")], "{keys:?}");
    a.call("fake.set_screen", json!({"session": "main", "terminal_id": "term-1", "text": agy_screen("queued-sending")}));
    until_outbox(&cw, "steering", |w| w.outbox().iter().any(|e| e.command_id == id && e.queue == Some(Delivery::Steer))).await;
    assert!(cw.outbox().iter().all(|e| e.command_id != st.command_id), "the steer itself leaves the outbox");

    // Recorded at the turn's next opening: settled.
    record(
        &file,
        json!({"step_index": 2, "source": "MODEL", "type": "GENERIC", "status": "RUNNING", "created_at": "2026-01-02T03:04:07Z",
               "content": "Created At: 2026-01-02T11:04:07+08:00\nTool is running as a background task with task id: c/task-2"}),
    );
    record(&file, prompt(3, text));
    a.call("fake.set_screen", json!({"session": "main", "terminal_id": "term-1", "text": agy_screen("working")}));
    until_outbox(&cw, "settled", |w| w.outbox().iter().all(|e| e.command_id != id)).await;

    // Idle: no steer.
    a.call("fake.set_terminal", json!({"session": "main", "terminal_id": "term-1", "status": "idle"}));
    until(&cw, "idle caps", |s| s.capabilities().reason(AGENT_STEER) == Some(UnavailableReason::NotWorking)).await;

    agent.kill().unwrap();
    let _ = agent.wait();
    ctl.shutdown();
}

/// Edit on a held message (agy, observed): Up over an empty box
/// gives back every held message, one per line; the source presses Up
/// once, sees the box filled and the queue emptied, then empties the box
/// with ctrl+u and backspace, a round at a time, while the turn goes on.
/// The client gets back both prompts (the agent's choice, not only the one
/// asked for), with their outbox entries gone. Refused with nothing
/// pressed: a message agy does not hold (`nothing_held`), a draft in the
/// terminal's box (`draft_present`).
#[tokio::test(flavor = "multi_thread")]
#[cfg(target_os = "linux")]
async fn agy_held_messages_are_taken_back_and_the_box_emptied() {
    use std::os::unix::process::CommandExt as _;
    let w = World::new();
    let home = w.root().join("agyhome");
    let app = home.join(".gemini/antigravity-cli");
    let one = "11111111-2222-4333-8444-555555555556";
    std::fs::create_dir_all(app.join("presence")).unwrap();
    let logs = app.join("brain").join(one).join(".system_generated/logs");
    std::fs::create_dir_all(&logs).unwrap();
    let file = logs.join("transcript_full.jsonl");
    record(
        &file,
        json!({"step_index": 0, "source": "USER_EXPLICIT", "type": "USER_INPUT", "status": "DONE", "created_at": "2026-01-02T03:04:05Z",
               "content": "<USER_REQUEST>\nfirst\n</USER_REQUEST>\n<ADDITIONAL_METADATA>\nx\n</ADDITIONAL_METADATA>"}),
    );
    record(
        &file,
        json!({"step_index": 1, "source": "MODEL", "type": "PLANNER_RESPONSE", "status": "DONE", "created_at": "2026-01-02T03:04:06Z",
               "tool_calls": [{"name": "run_command", "args": {"CommandLine": "make build"}}]}),
    );
    let lock = app.join(format!("presence/{one}.lock"));
    let a = w.source_env("A", &[("HOME", home.to_str().unwrap())]).start();
    let ha = w.hub("HA", &a, &[]).start();
    let ctl = client(vec![ha.device("laptop", "control")]);
    let m = MachineId::from(a.machine_id());
    let mut agent = std::process::Command::new("bash")
        .arg0("agy")
        .args(["-c", "exec 7<>\"$1\"; while :; do sleep 0.1; done", "agy"])
        .arg(&lock)
        .spawn()
        .unwrap();
    a.call("fake.set_terminal", json!({"session": "main", "terminal_id": "term-1", "agent": "agy", "pid": agent.id(), "status": "working"}));
    a.call("fake.set_screen", json!({"session": "main", "terminal_id": "term-1", "text": agy_screen("working")}));
    let v = wait_catalog(&ctl, m.as_str(), "bound", |v| v.state.terminals().any(|t| matches!(t.chat_binding, ChatBinding::Bound { .. }))).await;
    let t = v.state.terminals().find(|t| matches!(t.chat_binding, ChatBinding::Bound { .. })).unwrap().clone();
    let ChatBinding::Bound { conversation_id, .. } = t.chat_binding.clone() else { unreachable!() };
    let cw = ctl.watch_agent(&m, &conversation_id, None);
    until(&cw, "working", |s| s.item("u:0").is_some() && s.capabilities().allows(AGENT_EDIT_QUEUED)).await;

    let (first, second) = ("First: check the tests.", "Second: then the docs.");
    let s1 = cw.send_prompt(first, TIMEOUT).await.unwrap();
    assert_eq!(s1.receipt, Receipt::Delivered, "{s1:?}");
    let s2 = cw.send_prompt(second, TIMEOUT).await.unwrap();
    assert_eq!(s2.receipt, Receipt::Delivered, "{s2:?}");
    let held = agy_screen("queued-two");
    a.call("fake.set_screen", json!({"session": "main", "terminal_id": "term-1", "text": held}));
    until(&cw, "both held", |s| s.live().is_some_and(|l| l.queue.len() == 2)).await;

    // Not held: nothing pressed.
    let n = input_log(&a).len();
    let (r, taken) = cw.edit_queued("Something never sent.", TIMEOUT).await.unwrap();
    assert_eq!(reason(&r.receipt), "nothing_held");
    assert!(taken.is_empty());
    assert_eq!(input_log(&a).len(), n);
    cw.dismiss(&r.command_id);

    // A draft in the terminal's box: nothing pressed.
    assert!(held.contains("\n>\n"));
    a.call("fake.set_screen", json!({"session": "main", "terminal_id": "term-1", "text": agy_styled(&held.replace("\n>\n", "\n> my draft\n"))}));
    tokio::time::sleep(Duration::from_millis(800)).await;
    let (r, _) = cw.edit_queued(second, TIMEOUT).await.unwrap();
    assert_eq!(reason(&r.receipt), "draft_present");
    assert_eq!(input_log(&a).len(), n);
    cw.dismiss(&r.command_id);

    // Up gives back both; ctrl+u and backspace a round at a time.
    let taken_back = agy_styled(&agy_screen("queued-two-taken-back"));
    let one_line = taken_back.replace("  Second: then the docs.\n", "");
    assert_ne!(one_line, taken_back);
    a.call(
        "fake.set_screen",
        json!({"session": "main", "terminal_id": "term-1", "text": held,
               "on_key": [{"key": "up", "text": taken_back}, {"key": "ctrl+u", "text": one_line}, {"key": "ctrl+u", "text": agy_styled(&agy_screen("queued-cleared"))}]}),
    );
    until(&cw, "no draft", |s| s.capabilities().allows(PROMPT_SUBMIT) && s.capabilities().allows(AGENT_EDIT_QUEUED)).await;
    // The taken-back text in the terminal's box is no draft of the user's:
    // the composer never turns off for it.
    let done = std::cell::Cell::new(false);
    let poll = async {
        let mut ev = cw.subscribe();
        let mut seen = false;
        while !done.get() {
            seen |= cw.state().is_some_and(|s| s.capabilities().reason(PROMPT_SUBMIT) == Some(UnavailableReason::DraftPresent));
            let _ = tokio::time::timeout(Duration::from_millis(20), ev.recv()).await;
        }
        seen
    };
    let edit = async {
        let r = cw.edit_queued(second, TIMEOUT).await;
        tokio::time::sleep(Duration::from_millis(600)).await;
        done.set(true);
        r
    };
    let (r, seen_draft) = tokio::join!(edit, poll);
    let (r, taken) = r.unwrap();
    assert_eq!(r.receipt, Receipt::Delivered, "{r:?}");
    assert!(!seen_draft, "the composer turned off while the agent's box held the taken-back text");
    let keys: Vec<Option<String>> = input_log(&a)[n..].iter().map(|k| k["key"].as_str().map(str::to_owned)).collect();
    assert_eq!(keys.first().cloned().flatten().as_deref(), Some("up"), "{keys:?}");
    assert!(keys[1..].iter().all(|k| matches!(k.as_deref(), Some("ctrl+u" | "backspace"))), "{keys:?}");
    assert_eq!(keys.iter().filter(|k| k.as_deref() == Some("ctrl+u")).count(), 2, "{keys:?}");
    // The agent's choice: both, in its order, as sent.
    assert_eq!(taken.iter().map(|t| t.text.as_str()).collect::<Vec<_>>(), vec![first, second]);
    assert_eq!(taken[0].command_id.as_ref(), Some(&s1.command_id));
    assert_eq!(taken[1].command_id.as_ref(), Some(&s2.command_id));
    assert!(cw.outbox().iter().all(|e| e.command_id != s1.command_id && e.command_id != s2.command_id), "taken back: off the outbox");
    until(&cw, "queue empty", |s| s.live().is_some_and(|l| l.queue.is_empty())).await;

    // Idle: no edit (nothing can be held).
    a.call("fake.set_terminal", json!({"session": "main", "terminal_id": "term-1", "status": "idle"}));
    until(&cw, "idle caps", |s| s.capabilities().reason(AGENT_EDIT_QUEUED) == Some(UnavailableReason::NotWorking)).await;

    agent.kill().unwrap();
    let _ = agent.wait();
    ctl.shutdown();
}

/// An agy screen read with styles (as Herdr reads it), nothing faint: text
/// in its box is typed. A read without styles cannot tell it from agy's
/// faint placeholder (1.5.32) and reads the box as unreadable.
fn agy_styled(text: &str) -> String {
    format!("\x1b[0m{text}")
}

fn claude_screen(name: &str) -> String {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../yahui-agents/tests/fixtures/screens/claude").join(format!("{name}.ansi"));
    std::fs::read_to_string(p).unwrap()
}

/// Claude Code (2.1.332, observed): a message sent while it
/// works is held (its records: `queue-operation` enqueue; its screen: the
/// gray row over "Queued · ctrl+enter to send now"); `agent.steer` presses
/// ctrl+enter once, over an empty box only; Claude sends every held
/// message at once (`remove`, then a `queued_command` each), so the entry
/// goes from Queued to settled with no Steering in between.
#[tokio::test(flavor = "multi_thread")]
#[cfg(target_os = "linux")]
async fn claude_held_message_is_sent_now_with_ctrl_enter() {
    let w = World::new();
    let config = w.root().join("claude");
    std::fs::create_dir_all(config.join("sessions")).unwrap();
    std::fs::create_dir_all(config.join("projects/-w")).unwrap();
    let a = w.source_env("A", &[("CLAUDE_CONFIG_DIR", config.to_str().unwrap())]).start();
    let ha = w.hub("HA", &a, &[]).start();
    let ctl = client(vec![ha.device("laptop", "control")]);
    let m = MachineId::from(a.machine_id());
    let sid = "0199a0a0-0000-7000-8000-00000000abce";
    let mut agent = start_agent(&config, sid);
    let file = config.join(format!("projects/-w/{sid}.jsonl"));
    record(&file, user("u1", "Build the project, then report the result."));
    a.call("fake.set_terminal", json!({"session": "main", "terminal_id": "term-1", "agent": "claude", "pid": agent.id(), "status": "working"}));
    a.call("fake.set_screen", json!({"session": "main", "terminal_id": "term-1", "text": claude_screen("queued-two-sent")}));
    let v = wait_catalog(&ctl, m.as_str(), "bound", |v| v.state.terminals().any(|t| matches!(t.chat_binding, ChatBinding::Bound { .. }))).await;
    let t = v.state.terminals().find(|t| matches!(t.chat_binding, ChatBinding::Bound { .. })).unwrap().clone();
    let ChatBinding::Bound { conversation_id, .. } = t.chat_binding.clone() else { unreachable!() };
    let cw = ctl.watch_agent(&m, &conversation_id, None);
    until(&cw, "working", |s| s.capabilities().allows(PROMPT_SUBMIT) && s.capabilities().allows(AGENT_STEER)).await;

    // Nothing held on screen: nothing pressed.
    let n = input_log(&a).len();
    let r = cw.steer(TIMEOUT).await.unwrap();
    assert_eq!(reason(&r.receipt), "nothing_held");
    assert_eq!(input_log(&a).len(), n);
    cw.dismiss(&r.command_id);

    let text = "Please also run the linter.";
    let sent = cw.send_prompt(text, TIMEOUT).await.unwrap();
    assert_eq!(sent.receipt, Receipt::Delivered, "{sent:?}");
    let id = sent.command_id.clone();
    let q = |op: &str| json!({"type": "queue-operation", "operation": op, "content": text, "sessionId": sid, "timestamp": "2026-01-01T00:00:01Z"});
    record(&file, q("enqueue"));
    a.call("fake.set_screen", json!({"session": "main", "terminal_id": "term-1", "text": claude_screen("queued-one")}));
    until_outbox(&cw, "queued", |w| w.outbox().iter().any(|e| e.command_id == id && e.queue == Some(Delivery::Queued))).await;

    // A draft in the box: refused, nothing pressed.
    let placeholder = "\x1b[7mP\x1b[0m\x1b[2mress up to edit queued messages";
    let draft = claude_screen("queued-one").replace(placeholder, "a draft of mine");
    a.call("fake.set_screen", json!({"session": "main", "terminal_id": "term-1", "text": draft}));
    let n = input_log(&a).len();
    let r = cw.steer(TIMEOUT).await.unwrap();
    assert_eq!(reason(&r.receipt), "draft_present");
    assert_eq!(input_log(&a).len(), n);
    cw.dismiss(&r.command_id);

    // Empty box: ctrl+enter, once (kitty form in the fake's log).
    a.call("fake.set_screen", json!({"session": "main", "terminal_id": "term-1", "text": claude_screen("queued-one")}));
    let st = cw.steer(TIMEOUT).await.unwrap();
    assert_eq!(st.receipt, Receipt::Delivered, "{st:?}");
    let keys: Vec<Value> = input_log(&a)[n..].to_vec();
    assert_eq!(keys.iter().map(|k| (k["key"].as_str(), k["bytes"].as_str())).collect::<Vec<_>>(), vec![(Some("ctrl+enter"), Some("\x1b[13;5u"))], "{keys:?}");
    // Sent at once: the records say so; settled, never Steering.
    record(&file, q("remove"));
    record(
        &file,
        json!({"type": "attachment", "uuid": "a1", "parentUuid": "u1", "sessionId": sid, "timestamp": "2026-01-01T00:00:02Z", "cwd": "/w",
               "attachment": {"type": "queued_command", "prompt": text, "commandMode": "prompt", "origin": {"kind": "human"}}}),
    );
    a.call("fake.set_screen", json!({"session": "main", "terminal_id": "term-1", "text": claude_screen("queued-two-sent")}));
    until_outbox(&cw, "settled", |w| w.outbox().iter().all(|e| e.command_id != id && e.queue != Some(Delivery::Steer))).await;
    until(&cw, "nothing held", |s| s.live().is_some_and(|l| l.queue.is_empty())).await;

    agent.kill().unwrap();
    let _ = agent.wait();
    ctl.shutdown();
}

/// A turn that fails on an auth error (Claude Code's synthetic error
/// message, text invented) puts `live.auth` up: the
/// typed intents are `signed_out` whatever the status says (working here),
/// Stop keeps its own rule; a reply takes it down.
#[tokio::test(flavor = "multi_thread")]
#[cfg(target_os = "linux")]
async fn signed_out_agent_takes_no_typed_intent_until_a_reply() {
    let w = World::new();
    let config = w.root().join("claude");
    std::fs::create_dir_all(config.join("sessions")).unwrap();
    std::fs::create_dir_all(config.join("projects/-w")).unwrap();
    let a = w.source_env("A", &[("CLAUDE_CONFIG_DIR", config.to_str().unwrap())]).start();
    let ha = w.hub("HA", &a, &[]).start();
    let ctl = client(vec![ha.device("laptop", "control")]);
    let m = MachineId::from(a.machine_id());
    let sid = "0199a0a0-0000-7000-8000-00000000abcf";
    let mut agent = start_agent(&config, sid);
    let file = config.join(format!("projects/-w/{sid}.jsonl"));
    record(&file, user("u1", "Summarise the notes."));
    a.call("fake.set_terminal", json!({"session": "main", "terminal_id": "term-1", "agent": "claude", "pid": agent.id(), "status": "working"}));
    let rule = "─".repeat(60);
    a.call("fake.set_screen", json!({"session": "main", "terminal_id": "term-1", "text": format!("\n{rule}\n❯ \n{rule}\n  ⏸ manual mode on · ? for shortcuts\n")}));
    let v = wait_catalog(&ctl, m.as_str(), "bound", |v| v.state.terminals().any(|t| matches!(t.chat_binding, ChatBinding::Bound { .. }))).await;
    let t = v.state.terminals().find(|t| matches!(t.chat_binding, ChatBinding::Bound { .. })).unwrap().clone();
    let ChatBinding::Bound { conversation_id, .. } = t.chat_binding.clone() else { unreachable!() };
    let cw = ctl.watch_agent(&m, &conversation_id, None);
    until(&cw, "working", |s| s.capabilities().allows(PROMPT_SUBMIT) && s.capabilities().allows(AGENT_STEER)).await;

    record(
        &file,
        json!({"type":"assistant","uuid":"x1","parentUuid":"u1","sessionId":sid,"timestamp":"2026-01-01T00:00:01Z","cwd":"/w",
               "isApiErrorMessage":true,"error":"authentication_failed",
               "message":{"id":"x1","model":"<synthetic>","role":"assistant","stop_reason":"stop_sequence",
                          "content":[{"type":"text","text":"Invented login-expired words · run /login\nsecond line"}]}}),
    );
    let s = until(&cw, "signed out", |s| s.live().is_some_and(|l| l.auth.is_some())).await;
    let auth = s.live().unwrap().auth.clone().unwrap();
    assert_eq!(auth.state, AuthStatus::SignedOut);
    assert_eq!(auth.detail.as_deref(), Some("Invented login-expired words · run /login"));
    assert_eq!((auth.url, auth.code), (None, None));
    let s = until(&cw, "signed_out caps", |s| s.capabilities().reason(PROMPT_SUBMIT) == Some(UnavailableReason::SignedOut)).await;
    for k in [AGENT_STEER, AGENT_EDIT_QUEUED] {
        assert_eq!(s.capabilities().reason(k), Some(UnavailableReason::SignedOut), "{k}");
    }
    assert!(s.capabilities().allows(AGENT_INTERRUPT), "Stop keeps its own rule");

    // A reply: signed in again.
    record(&file, user("u2", "again"));
    record(
        &file,
        json!({"type":"assistant","uuid":"a2","parentUuid":"u2","sessionId":sid,"timestamp":"2026-01-01T00:00:03Z","cwd":"/w",
               "message":{"id":"m2","model":"model-x","role":"assistant","stop_reason":"end_turn","content":[{"type":"text","text":"Done."}]}}),
    );
    let s = until(&cw, "signed in", |s| s.live().is_some_and(|l| l.auth.is_none()) && s.capabilities().allows(PROMPT_SUBMIT)).await;
    assert!(s.capabilities().allows(AGENT_STEER));

    agent.kill().unwrap();
    let _ = agent.wait();
    ctl.shutdown();
}

fn nix_kill(pid: u32, sig: &str) {
    let ok = std::process::Command::new("kill").args([&format!("-{sig}"), &pid.to_string()]).status().unwrap();
    assert!(ok.success());
}

/// Claude Code bound in `main`/`term-1` (idle, empty input box), and a
/// control client that follows a send every `step` for at most `limit`.
struct Bound {
    _w: World,
    a: Src,
    _ha: HubProc,
    cl: yahui_client::Client,
    m: MachineId,
    conversation: yahui_protocol::ConversationId,
    file: std::path::PathBuf,
    agent: std::process::Child,
}

async fn bound_claude(sid: &str, step: Duration, limit: Duration) -> Bound {
    let w = World::new();
    let config = w.root().join("claude");
    std::fs::create_dir_all(config.join("sessions")).unwrap();
    std::fs::create_dir_all(config.join("projects/-w")).unwrap();
    let a = w.source_env("A", &[("CLAUDE_CONFIG_DIR", config.to_str().unwrap())]).start();
    let ha = w.hub("HA", &a, &[]).start();
    let cl = yahui_client::Client::start(
        vec![ha.device("laptop", "control")],
        yahui_client::ClientOptions { follow_steps: vec![step], follow_limit: limit, ..fast_options() },
    );
    let m = MachineId::from(a.machine_id());
    let agent = start_agent(&config, sid);
    a.call("fake.set_terminal", json!({"session": "main", "terminal_id": "term-1", "agent": "claude", "pid": agent.id(), "status": "idle"}));
    let rule = "─".repeat(60);
    a.call("fake.set_screen", json!({"session": "main", "terminal_id": "term-1", "text": format!("\n{rule}\n❯ \n{rule}\n  ⏸ manual mode on · ? for shortcuts\n")}));
    let v = wait_catalog(&cl, m.as_str(), "bound", |v| v.state.terminals().any(|t| matches!(t.chat_binding, ChatBinding::Bound { .. }))).await;
    let t = v.state.terminals().find(|t| matches!(t.chat_binding, ChatBinding::Bound { .. })).unwrap().clone();
    let ChatBinding::Bound { conversation_id, .. } = t.chat_binding.clone() else { unreachable!() };
    let file = config.join(format!("projects/-w/{sid}.jsonl"));
    Bound { _w: w, a, _ha: ha, cl, m, conversation: conversation_id, file, agent }
}

fn unconfirmed(w: &AgentWatch, id: &yahui_protocol::CommandId) -> Option<String> {
    w.outbox().iter().find(|e| &e.command_id == id).and_then(|e| e.unconfirmed.clone())
}

/// A send whose follow-up ends without a final record (here: the follow
/// limit passes while the terminal never answers) used to stay "Sending"
/// forever. Its entry now reads unconfirmed ("Couldn't confirm delivery"),
/// the conversation is watched afresh, and the record showing the message
/// settles it as shown.
#[tokio::test(flavor = "multi_thread")]
#[cfg(target_os = "linux")]
async fn an_unconfirmed_send_is_held_then_settled_when_the_record_shows_it() {
    let mut b = bound_claude("0199a0a0-0000-7000-8000-00000000ab01", Duration::from_millis(200), Duration::from_secs(2)).await;
    let cw = b.cl.watch_agent(&b.m, &b.conversation, None);
    until(&cw, "caps", |s| s.capabilities().allows(PROMPT_SUBMIT)).await;
    let mut ev = cw.subscribe();
    b.a.call("fake.hold", json!({"kind": "agent.input"}));
    let sent = cw.send_prompt("first held", Duration::from_secs(1)).await.unwrap();
    assert_eq!(sent.receipt, Receipt::Pending, "{sent:?}");
    assert!(unconfirmed(&cw, &sent.command_id).is_none());
    until_outbox(&cw, "unconfirmed", |w| unconfirmed(w, &sent.command_id).as_deref() == Some("limit_passed")).await;
    let e = cw.outbox().into_iter().find(|e| e.command_id == sent.command_id).unwrap();
    assert_eq!(e.receipt(), Receipt::Pending, "not a failure");
    // The conversation is read again.
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Ok(AgentWatchEvent::Resync { reason }) = ev.recv().await {
                if reason.contains("unconfirmed") {
                    return;
                }
            }
        }
    })
    .await
    .expect("a resync after the unconfirmed send");
    // The record shows it: settled, the item named.
    record(&b.file, user("u1", "first held"));
    until_outbox(&cw, "settled", |w| w.outbox().is_empty()).await;
    assert_eq!(cw.shown(&sent.command_id).map(|i| i.to_string()), Some("u:u1".into()));
    b.a.call("fake.release", json!({}));
    b.agent.kill().unwrap();
    let _ = b.agent.wait();
    b.cl.shutdown();
}

/// The source restarts without the send's record (three
/// `command_not_found`): the entry reads unconfirmed (`source_lost`) and
/// stays while the record does not show it; Retry submits the same text as
/// a new command, which takes its place and settles as usual.
#[tokio::test(flavor = "multi_thread")]
#[cfg(target_os = "linux")]
async fn an_unconfirmed_send_lost_by_the_source_is_retried_by_the_user() {
    let mut b = bound_claude("0199a0a0-0000-7000-8000-00000000ab02", Duration::from_millis(200), Duration::from_secs(60)).await;
    let cw = b.cl.watch_agent(&b.m, &b.conversation, None);
    until(&cw, "caps", |s| s.capabilities().allows(PROMPT_SUBMIT)).await;
    b.a.call("fake.hold", json!({"kind": "agent.input"}));
    let sent = cw.send_prompt("second held", Duration::from_secs(1)).await.unwrap();
    assert_eq!(sent.receipt, Receipt::Pending, "{sent:?}");
    b.a.kill();
    for e in std::fs::read_dir(b.a.state.join("journal")).unwrap() {
        std::fs::remove_file(e.unwrap().path()).unwrap();
    }
    b.a.restart();
    until_outbox(&cw, "unconfirmed", |w| unconfirmed(w, &sent.command_id).as_deref() == Some("source_lost")).await;
    until(&cw, "free again", |s| s.capabilities().allows(PROMPT_SUBMIT)).await;
    // Not shown by the record: it stays (nothing resent by itself).
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(unconfirmed(&cw, &sent.command_id).as_deref(), Some("source_lost"));
    let typed = |a: &Src| input_log(a).iter().filter(|e| e["text"] == "second held").count();
    let before = typed(&b.a);
    // Retry: a new command with the same text, in the entry's place.
    let r = cw.retry(&sent.command_id, TIMEOUT).await.unwrap();
    assert_eq!(r.receipt, Receipt::Delivered, "{r:?}");
    assert_ne!(r.command_id, sent.command_id);
    assert_eq!(typed(&b.a), before + 1, "typed once more");
    let ob = cw.outbox();
    assert_eq!(ob.len(), 1, "{ob:?}");
    assert_eq!((ob[0].command_id.clone(), ob[0].unconfirmed.clone()), (r.command_id.clone(), None));
    // A delivered entry is not retried.
    match cw.retry(&r.command_id, TIMEOUT).await {
        Err(SendError::Cannot { code, .. }) => assert_eq!(code, "not_unconfirmed"),
        other => panic!("{other:?}"),
    }
    record(&b.file, user("u2", "second held"));
    until_outbox(&cw, "settled", |w| w.outbox().is_empty()).await;
    assert_eq!(cw.shown(&r.command_id).map(|i| i.to_string()), Some("u:u2".into()));
    b.agent.kill().unwrap();
    let _ = b.agent.wait();
    b.cl.shutdown();
}
