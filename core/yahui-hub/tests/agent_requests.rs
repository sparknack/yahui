//! Pending requests read from the terminal screen, the typing gate's screen
//! check and answering by keys, through a real hub with the fake backend.
//!
//! Real: source (binding, screen reads, Codex's screen reader, requests in
//! live state, capabilities, the answer's verified keystrokes, journal),
//! hub, client library. Simulated: the agent (a process holding a Codex
//! rollout open, as Codex does) and the terminal (`fake.set_screen`: the
//! fake moves the selection mark on arrow keys and shows the `after`
//! screen once Enter answers the dialog).

mod common;

use common::*;
use serde_json::{json, Value};
use std::time::Duration;
use yahui_client::{AgentWatch, AgentWatchEvent, SendError, SubmitError};
use yahui_protocol::agent::{AnswerBy, AnswerItem, ChatBinding, ConversationState, Receipt, RequestKind, UnavailableReason, AGENT_INTERRUPT, PROMPT_SUBMIT, REQUEST_ANSWER};
use yahui_protocol::MachineId;

const SID: &str = "0199a0a0-0000-7000-8000-0000000c0dex";

fn footer() -> &'static str {
    "\n  GPT-6-Luna low · Context 90% left · proj · main\n"
}

fn idle() -> String {
    format!("\x1b[0m\n\x1b[1m› \x1b[0m\x1b[2mAsk Codex to do anything\x1b[0m\n{}", footer())
}

fn draft() -> String {
    format!("\x1b[0m\n\x1b[1m› \x1b[0mmy unsent draft\n{}", footer())
}

fn plan() -> String {
    [
        "• Proposed Plan",
        "",
        "  1. Append green.",
        "",
        "",
        "  Implement this plan?",
        "",
        "› 1. Yes, implement this plan          Switch to Default and start coding",
        "  2. Yes, clear context and implement  Start a fresh thread",
        "  3. No, stay in Plan mode             Continue planning with the model",
        "",
        "  enter select · esc back",
    ]
    .join("\n")
}

fn permission(cmd: &str) -> String {
    [
        "• Exploring".to_owned(),
        "".into(),
        "".into(),
        "  Would you like to run the following command?".into(),
        "".into(),
        "  Reason: May I run it?".into(),
        "".into(),
        format!("  $ {cmd}"),
        "".into(),
        "› 1. Yes, proceed (y)".into(),
        format!("  2. Yes, and don't ask again for commands that start with `{cmd}` (p)"),
        "  3. No, and tell Codex what to do differently (esc)".into(),
        "".into(),
        "  Press enter to confirm or esc to cancel".into(),
    ]
    .join("\n")
}

async fn until(w: &AgentWatch, what: &str, f: impl Fn(&ConversationState) -> bool) -> ConversationState {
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
            Err(_) => panic!("{what}: timed out; live {:?} caps {:?}", w.state().and_then(|s| s.live().cloned()), w.state().map(|s| s.capabilities().clone())),
        }
    }
}

fn keys(a: &Src) -> Vec<String> {
    a.call("fake.input_log", json!({}))
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|e| if e["kind"] == "key" { e["key"].as_str().unwrap().to_owned() } else { format!("prompt:{}", e["text"].as_str().unwrap()) })
        .collect()
}

fn screen(a: &Src, text: &str, after: Option<&str>) {
    let mut p = json!({"session": "main", "terminal_id": "term-1", "text": text});
    if let Some(x) = after {
        p["after"] = json!(x);
    }
    a.call("fake.set_screen", p);
}

fn status(a: &Src, s: &str) {
    a.call("fake.set_terminal", json!({"session": "main", "terminal_id": "term-1", "status": s}));
}

/// Waits for the command's final record and returns (receipt, record).
async fn settle(w: &AgentWatch, sent: yahui_client::Sent) -> (Receipt, yahui_protocol::command::Command) {
    let deadline = tokio::time::Instant::now() + TIMEOUT;
    loop {
        let rec = w.check(&sent.command_id).await.unwrap();
        let r = Receipt::of(&rec);
        if r != Receipt::Pending || tokio::time::Instant::now() > deadline {
            return (r, rec);
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

fn reason(r: &Receipt) -> &str {
    match r {
        Receipt::Refused { reason, .. } => reason,
        other => panic!("not refused: {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
#[cfg(target_os = "linux")]
async fn requests_from_the_screen_are_answered_by_verified_keys() {
    let w = World::new();
    let codex = w.root().join("codex");
    let dir = codex.join("sessions/2026/11/26");
    std::fs::create_dir_all(&dir).unwrap();
    let sid = SID.replace('x', "1");
    let rollout = dir.join(format!("rollout-2026-11-26T00-00-00-{sid}.jsonl"));
    std::fs::write(&rollout, format!("{}\n", json!({"timestamp": "2026-11-26T00:00:00Z", "type": "session_meta", "payload": {"id": sid, "source": "cli", "cwd": "/w", "cli_version": "0.170.0"}}))).unwrap();
    // A process holding the rollout open for writing, as Codex does.
    let mut agent = std::process::Command::new("sh")
        .args(["-c", "exec 3>>\"$0\"; exec sleep 300", rollout.to_str().unwrap()])
        .spawn()
        .unwrap();
    let mut a = w.source_env("A", &[("CODEX_HOME", codex.to_str().unwrap())]).start();
    let ha = w.hub("HA", &a, &[]).start();
    let ctl = client(vec![ha.device("laptop", "control")]);
    let ro = client(vec![ha.device("phone", "read")]);
    let m = MachineId::from(a.machine_id());
    screen(&a, &idle(), None);
    a.call("fake.set_terminal", json!({"session": "main", "terminal_id": "term-1", "agent": "codex", "pid": agent.id(), "status": "done"}));
    let v = wait_catalog(&ctl, m.as_str(), "bound", |v| v.state.terminals().any(|t| matches!(t.chat_binding, ChatBinding::Bound { .. }))).await;
    let t = v.state.terminals().find(|t| matches!(t.chat_binding, ChatBinding::Bound { .. })).unwrap().clone();
    let ChatBinding::Bound { conversation_id, .. } = t.chat_binding.clone() else { unreachable!() };
    let cw = ctl.watch_agent(&m, &conversation_id, None);
    let rw = ro.watch_agent(&m, &conversation_id, None);
    until(&cw, "idle caps", |s| s.capabilities().allows(PROMPT_SUBMIT)).await;

    // An empty input box (the faint placeholder): the prompt is typed.
    let sent = cw.send_prompt("hello", TIMEOUT).await.unwrap();
    assert_eq!(sent.receipt, Receipt::Delivered, "{sent:?}");
    assert_eq!(keys(&a), ["prompt:hello"]);

    // A draft in the box: refused, nothing typed; the capability says so.
    screen(&a, &draft(), None);
    let r = cw.send_prompt("second", TIMEOUT).await.unwrap();
    assert_eq!(reason(&r.receipt), "draft_present");
    cw.dismiss(&r.command_id);
    until(&cw, "draft caps", |s| s.capabilities().reason(PROMPT_SUBMIT) == Some(UnavailableReason::DraftPresent)).await;
    assert_eq!(keys(&a).len(), 1);
    // The draft deleted in the terminal (no status change, no new record):
    // sending is offered again; typed again: refused again (seen in v0.0.1).
    screen(&a, &idle(), None);
    until(&cw, "draft deleted", |s| s.capabilities().allows(PROMPT_SUBMIT)).await;
    screen(&a, &draft(), None);
    until(&cw, "draft typed again", |s| s.capabilities().reason(PROMPT_SUBMIT) == Some(UnavailableReason::DraftPresent)).await;
    screen(&a, &idle(), None);
    until(&cw, "deleted again", |s| s.capabilities().allows(PROMPT_SUBMIT)).await;
    assert_eq!(keys(&a).len(), 1);

    // A plan dialog the status reports as `done`: a request with the
    // screen's options; typing is refused (`request_pending`).
    screen(&a, &plan(), Some(&idle()));
    status(&a, "working");
    status(&a, "done");
    let s = until(&cw, "plan request", |s| s.live().is_some_and(|l| l.requests.len() == 1)).await;
    let req = s.live().unwrap().requests[0].clone();
    assert_eq!(req.kind, RequestKind::PlanApproval);
    assert_eq!(req.title.as_deref(), Some("Implement this plan?"));
    let labels: Vec<_> = req.options.iter().map(|o| (o.id.as_str().to_owned(), o.label.clone(), o.kind.as_str().to_owned())).collect();
    assert_eq!(
        labels,
        [
            ("o1".to_owned(), "Yes, implement this plan".to_owned(), "allow_once".to_owned()),
            ("o2".into(), "Yes, clear context and implement".into(), "allow_once".into()),
            ("o3".into(), "No, stay in Plan mode".into(), "reject_once".into())
        ]
    );
    assert!(req.unavailable.is_none());
    let s = until(&cw, "plan caps", |s| s.capabilities().allows(REQUEST_ANSWER)).await;
    assert_eq!(s.capabilities().reason(PROMPT_SUBMIT), Some(UnavailableReason::RequestPending));
    let r = cw.send_prompt("typed into the plan?", TIMEOUT).await.unwrap();
    assert_eq!(reason(&r.receipt), "request_pending");
    cw.dismiss(&r.command_id);

    // A read device sees the request but cannot answer it.
    let rs = until(&rw, "read sees it", |s| s.live().is_some_and(|l| !l.requests.is_empty())).await;
    assert_eq!(rs.capabilities().reason(REQUEST_ANSWER), Some(UnavailableReason::ViewOnly));
    match rw.answer(req.id.as_str(), "o1", None, Vec::new(), TIMEOUT).await {
        Err(SendError::Submit(SubmitError::Refused(e))) => assert_eq!(e.code().as_deref(), Some("forbidden")),
        other => panic!("read device: {other:?}"),
    }

    // `agent.screen`: the classified screen and the request it is.
    let v: Value = ctl.call(&m, "agent.screen", json!({"machine_id": m, "terminal_id": t.id})).await.unwrap();
    assert_eq!(v["screen"]["state"], "dialog");
    assert_eq!(v["screen"]["dialog"]["kind"], "plan_approval");
    assert_eq!(v["request_id"], json!(req.id));

    // Answered with the third option: two arrows, the selection checked,
    // Enter; the dialog goes and so does the request.
    let sent = cw.answer(req.id.as_str(), "o3", None, Vec::new(), TIMEOUT).await.unwrap();
    let (r, rec) = settle(&cw, sent).await;
    if r != Receipt::Delivered {
        let wd = a.call("fake.world", json!({}));
        eprintln!("KEYS {:?}\nSCREEN {}", keys(&a), wd["sessions"]["main"]["terminals"].as_array().unwrap().iter().find(|t| t["id"] == "term-1").unwrap()["screen"].as_str().unwrap());
    }
    assert_eq!(r, Receipt::Delivered, "{rec:?}");
    assert_eq!(rec.result.as_ref().unwrap()["outcome"], "sent");
    assert_eq!(rec.result.as_ref().unwrap()["confirmed"], true);
    assert_eq!(keys(&a)[1..], ["down", "down", "enter"]);
    until(&cw, "plan gone", |s| s.live().is_some_and(|l| l.requests.is_empty())).await;

    // A permission dialog (blocked): stale requests and options are refused
    // with nothing pressed; the right one is answered with Enter only.
    screen(&a, &permission("ls -la"), Some(&idle()));
    status(&a, "blocked");
    let s = until(&cw, "permission", |s| s.live().is_some_and(|l| l.requests.first().is_some_and(|r| r.kind == RequestKind::Permission))).await;
    let req2 = s.live().unwrap().requests[0].clone();
    assert_eq!(req2.subject.as_ref().and_then(|s| s.command.as_deref()), Some("ls -la"));
    assert_eq!(req2.options[1].kind.as_str(), "allow_always");
    assert_ne!(req2.id, req.id);
    let n = keys(&a).len();
    let (r, rec) = settle(&cw, cw.answer(req.id.as_str(), "o1", None, Vec::new(), TIMEOUT).await.unwrap()).await;
    assert_eq!(reason(&r), "request_changed");
    assert_eq!(rec.error.unwrap().details.unwrap()["current_request_id"], json!(req2.id));
    let (r, _) = settle(&cw, cw.answer(req2.id.as_str(), "o9", None, Vec::new(), TIMEOUT).await.unwrap()).await;
    assert_eq!(reason(&r), "option_gone");
    let (r, _) = settle(&cw, cw.answer(req2.id.as_str(), "o1", Some("why".into()), Vec::new(), TIMEOUT).await.unwrap()).await;
    assert_eq!(reason(&r), "text_unsupported");
    // The command changed on the screen: the old request's options are stale.
    screen(&a, &permission("ls -lah"), Some(&idle()));
    let (r, _) = settle(&cw, cw.answer(req2.id.as_str(), "o1", None, Vec::new(), TIMEOUT).await.unwrap()).await;
    assert_eq!(reason(&r), "request_changed");
    assert_eq!(keys(&a).len(), n, "nothing pressed for a refused answer");
    let s = until(&cw, "new permission", |s| s.live().is_some_and(|l| l.requests.first().is_some_and(|r| r.id != req2.id))).await;
    let req3 = s.live().unwrap().requests[0].clone();
    let (r, rec) = settle(&cw, cw.answer(req3.id.as_str(), "o1", None, Vec::new(), TIMEOUT).await.unwrap()).await;
    assert_eq!(r, Receipt::Delivered, "{rec:?}");
    assert_eq!(keys(&a)[n..], ["enter"]);
    status(&a, "working");
    until(&cw, "answered", |s| s.live().is_some_and(|l| l.requests.is_empty())).await;

    // Answered in the terminal: the request leaves the live state, with no
    // word about where.
    screen(&a, &permission("pwd"), Some(&idle()));
    status(&a, "blocked");
    until(&cw, "asked again", |s| s.live().is_some_and(|l| l.requests.len() == 1)).await;
    screen(&a, &idle(), None);
    status(&a, "working");
    until(&cw, "gone", |s| s.live().is_some_and(|l| l.requests.is_empty())).await;
    // With no dialog on the screen an answer is refused: request_gone.
    let (r, _) = settle(&cw, cw.answer(req3.id.as_str(), "o1", None, Vec::new(), TIMEOUT).await.unwrap()).await;
    assert_eq!(reason(&r), "request_gone");

    agent.kill().unwrap();
    let _ = agent.wait();
    a.kill();
    ctl.shutdown();
    ro.shutdown();
}

/// Codex 0.172's asynchronous question, collapsed in the queue panel, read
/// as plain text (herdr-core's `terminal.read`: no styles, so the input
/// box's placeholder cannot be told from a draft). Before, such a read made
/// every collapsed question `answer_in_terminal` / `input_unreadable` ("can
/// select but cannot submit"): Codex takes the key that opens
/// the question before its input box either way. Now it is answered as the
/// queue card's question form (03.03 §9): the record's question with its
/// options and a typed answer, sent with the submit option; the keys are
/// the panel's key, the opened editor checked against the question, the
/// arrows, Enter.
#[tokio::test(flavor = "multi_thread")]
#[cfg(target_os = "linux")]
async fn a_collapsed_codex_question_read_as_text_is_answered() {
    let w = World::new();
    let codex = w.root().join("codex");
    let dir = codex.join("sessions/2026/12/01");
    std::fs::create_dir_all(&dir).unwrap();
    let sid = SID.replace('x', "2");
    let rollout = dir.join(format!("rollout-2026-12-01T00-00-00-{sid}.jsonl"));
    let ts = "2026-12-01T00:00:00Z";
    let rec = |t: &str, p: Value| json!({"timestamp": ts, "type": t, "payload": p}).to_string();
    let lines = [
        rec("session_meta", json!({"id": sid, "source": "cli", "cwd": "/w", "cli_version": "0.172.0", "originator": "codex_cli_rs", "timestamp": ts})),
        rec("event_msg", json!({"type": "task_started", "turn_id": "t1"})),
        rec("event_msg", json!({"type": "item_completed", "turn_id": "t1", "item": {"type": "UserMessage", "id": "u1", "content": [{"type": "text", "text": "ask me"}]}})),
        rec(
            "response_item",
            json!({"type": "function_call", "name": "request_user_input_async", "arguments": "{\"questions\":[{\"title\":\"Which color?\",\"options\":[\"Red\",\"Green\"]}]}", "call_id": "call_9"}),
        ),
        rec("response_item", json!({"type": "function_call_output", "call_id": "call_9", "output": "{\"accepted\":true}"})),
    ];
    std::fs::write(&rollout, lines.join("\n") + "\n").unwrap();
    let mut agent = std::process::Command::new("sh")
        .args(["-c", "exec 3>>\"$0\"; exec sleep 300", rollout.to_str().unwrap()])
        .spawn()
        .unwrap();
    let mut a = w.source_env("A", &[("CODEX_HOME", codex.to_str().unwrap())]).start();
    let ha = w.hub("HA", &a, &[]).start();
    let ctl = client(vec![ha.device("laptop", "control")]);
    let m = MachineId::from(a.machine_id());
    let foot = "\n  GPT-6-Luna low · ~/w\n  ← for agents · ? for shortcuts\n";
    let idle = format!("› Ask Codex to do anything\n{foot}");
    let collapsed = format!("• Working (12s • esc to interrupt)\n\n• Queued follow-up inputs\n  ? 1 question\n    ⇧← to answer\n\n\n{idle}");
    let opened = [
        "• Working (13s • esc to interrupt)",
        "",
        "• Queued follow-up inputs",
        "",
        "",
        "  Which color?",
        "",
        "  › 1. Red",
        "    2. Green",
        "    3. Other",
        "",
        "  enter submit   ⌃] skip   ⇧→ main prompt",
    ]
    .join("\n");
    a.call("fake.set_screen", json!({"session": "main", "terminal_id": "term-1", "text": collapsed, "after": idle, "on_key": {"key": "shift+left", "text": opened}}));
    a.call("fake.set_terminal", json!({"session": "main", "terminal_id": "term-1", "agent": "codex", "pid": agent.id(), "status": "blocked"}));
    let v = wait_catalog(&ctl, m.as_str(), "bound", |v| v.state.terminals().any(|t| matches!(t.chat_binding, ChatBinding::Bound { .. }))).await;
    let t = v.state.terminals().find(|t| matches!(t.chat_binding, ChatBinding::Bound { .. })).unwrap().clone();
    let ChatBinding::Bound { conversation_id, .. } = t.chat_binding.clone() else { unreachable!() };
    let cw = ctl.watch_agent(&m, &conversation_id, None);
    let s = until(&cw, "question", |s| s.live().is_some_and(|l| l.requests.first().is_some_and(|r| !r.questions.is_empty() && !r.questions[0].text.is_empty()))).await;
    let req = s.live().unwrap().requests[0].clone();
    assert_eq!(req.kind, RequestKind::Question);
    assert_eq!((req.unavailable, req.unavailable_detail.as_deref()), (None, None));
    // One question form: the submit option, the record's question with its
    // options, a typed answer offered ("Other" in the editor).
    assert_eq!(req.answer_by, Some(AnswerBy::Questions));
    assert_eq!(req.options.iter().map(|o| (o.id.as_str(), o.label.as_str())).collect::<Vec<_>>(), [("submit", "Submit")]);
    let [q] = req.questions.as_slice() else { panic!("one question: {req:?}") };
    assert_eq!(q.text, "Which color?");
    assert_eq!(q.options.iter().map(|o| o.label.as_str()).collect::<Vec<_>>(), ["Red", "Green"]);
    assert_eq!(q.allows_text, Some(true));
    until(&cw, "answerable", |s| s.capabilities().allows(REQUEST_ANSWER)).await;
    // Asynchronous: the agent keeps working (Herdr says `blocked`), so a message and Stop stay possible.
    assert_eq!(req.blocking, Some(false));
    let s = until(&cw, "prompt allowed", |s| s.capabilities().allows(PROMPT_SUBMIT)).await;
    assert!(s.capabilities().allows(AGENT_INTERRUPT), "{:?}", s.capabilities());
    // Refused before any key: an option of the editor instead of the submit
    // option, no answer for the question, a typed answer of two lines (the
    // editor's "Other" takes one).
    assert_eq!(req.types_text, Some(true));
    let choice = |i: usize| vec![AnswerItem { question_id: q.id.clone(), option_ids: vec![q.options[i].id.clone()], text: None }];
    let (r, _) = settle(&cw, cw.answer(req.id.as_str(), "o2", None, Vec::new(), TIMEOUT).await.unwrap()).await;
    assert_eq!(reason(&r), "option_gone");
    let (r, _) = settle(&cw, cw.answer(req.id.as_str(), "submit", None, Vec::new(), TIMEOUT).await.unwrap()).await;
    assert_eq!(reason(&r), "option_gone");
    let typed = vec![AnswerItem { question_id: q.id.clone(), option_ids: Vec::new(), text: Some("blue\nsky".into()) }];
    let (r, _) = settle(&cw, cw.answer(req.id.as_str(), "submit", None, typed, TIMEOUT).await.unwrap()).await;
    assert_eq!(reason(&r), "text_unsupported");
    assert!(keys(&a).is_empty(), "{:?}", keys(&a));
    let sent = cw.answer(req.id.as_str(), "submit", None, choice(1), TIMEOUT).await.unwrap();
    let (r, rec) = settle(&cw, sent).await;
    assert_eq!(r, Receipt::Delivered, "{rec:?}");
    assert_eq!(rec.result.as_ref().unwrap()["confirmed"], true);
    assert_eq!(keys(&a), ["shift+left", "down", "enter"]);
    status(&a, "working");
    until(&cw, "answered", |s| s.live().is_some_and(|l| l.requests.is_empty())).await;

    agent.kill().unwrap();
    let _ = agent.wait();
    a.kill();
    ctl.shutdown();
}
