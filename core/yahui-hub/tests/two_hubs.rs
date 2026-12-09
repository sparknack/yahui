//! Two managing hubs on one machine (docs/02-gateway/02.07 "Two Macs"):
//! the two Macs' hubs both reach the same source, and their owners act on
//! the same agent at the same time. The source's write gate and request
//! answering decide: prompts are typed one after the other, never
//! interleaved; of two answers to one request exactly one is sent and the
//! other is refused with the existing reason, nothing pressed for it.
//!
//! Real: source (binding, screen reads, the write gate, journal), two hubs,
//! two client libraries. Simulated: the agent (a process holding a Codex
//! rollout open) and the terminal (`fake.set_screen`).

mod common;

use common::*;
use serde_json::json;
use std::time::Duration;
use yahui_client::{AgentWatch, AgentWatchEvent};
use yahui_protocol::agent::{
    ChatBinding, ConversationState, Receipt, PROMPT_SUBMIT, REQUEST_ANSWER,
};
use yahui_protocol::MachineId;

const SID: &str = "0199a0a0-0000-7000-8000-0000000c0de2";

fn footer() -> &'static str {
    "\n  GPT-6-Luna low · Context 90% left · proj · main\n"
}

fn idle() -> String {
    format!(
        "\x1b[0m\n\x1b[1m› \x1b[0m\x1b[2mAsk Codex to do anything\x1b[0m\n{}",
        footer()
    )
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

fn keys(a: &Src) -> Vec<String> {
    a.call("fake.input_log", json!({}))
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|e| {
            if e["kind"] == "key" {
                e["key"].as_str().unwrap().to_owned()
            } else {
                format!("prompt:{}", e["text"].as_str().unwrap())
            }
        })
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
    a.call(
        "fake.set_terminal",
        json!({"session": "main", "terminal_id": "term-1", "status": s}),
    );
}

async fn settle(w: &AgentWatch, sent: yahui_client::Sent) -> Receipt {
    let deadline = tokio::time::Instant::now() + TIMEOUT;
    loop {
        let rec = w.check(&sent.command_id).await.unwrap();
        let r = Receipt::of(&rec);
        if r != Receipt::Pending || tokio::time::Instant::now() > deadline {
            return r;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
#[cfg(target_os = "linux")]
async fn two_hubs_act_on_one_agent_at_once_and_the_source_decides() {
    let w = World::new();
    let codex = w.root().join("codex");
    let dir = codex.join("sessions/2026/11/26");
    std::fs::create_dir_all(&dir).unwrap();
    let rollout = dir.join(format!("rollout-2026-11-26T00-00-00-{SID}.jsonl"));
    std::fs::write(&rollout, format!("{}\n", json!({"timestamp": "2026-11-26T00:00:00Z", "type": "session_meta", "payload": {"id": SID, "source": "cli", "cwd": "/w", "cli_version": "0.170.0"}}))).unwrap();
    let mut agent = std::process::Command::new("sh")
        .args([
            "-c",
            "exec 3>>\"$0\"; exec sleep 300",
            rollout.to_str().unwrap(),
        ])
        .spawn()
        .unwrap();
    let mut a = w
        .source_env("A", &[("CODEX_HOME", codex.to_str().unwrap())])
        .start();
    // Two Macs' hubs on the same machine's one source.
    let ha = w.hub("MacA", &a, &[]).start();
    let hb = w.hub("MacB", &a, &[]).start();
    let ca = client(vec![ha.device("mac-a", "control")]);
    let cb = client(vec![hb.device("mac-b", "control")]);
    let m = MachineId::from(a.machine_id());
    screen(&a, &idle(), None);
    a.call("fake.set_terminal", json!({"session": "main", "terminal_id": "term-1", "agent": "codex", "pid": agent.id(), "status": "done"}));
    let bound = |v: &yahui_client::CatalogView| {
        v.state
            .terminals()
            .any(|t| matches!(t.chat_binding, ChatBinding::Bound { .. }))
    };
    let v = wait_catalog(&ca, m.as_str(), "bound via A", bound).await;
    wait_catalog(&cb, m.as_str(), "bound via B", bound).await;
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
    let wa = ca.watch_agent(&m, &conversation_id, None);
    let wb = cb.watch_agent(&m, &conversation_id, None);
    until(&wa, "A may type", |s| {
        s.capabilities().allows(PROMPT_SUBMIT)
    })
    .await;
    until(&wb, "B may type", |s| {
        s.capabilities().allows(PROMPT_SUBMIT)
    })
    .await;

    // Both Macs send a prompt at the same moment: the write gate serializes
    // them; each prompt is typed whole, once, or refused (never mixed).
    let (ra, rb) = tokio::join!(
        wa.send_prompt("from mac a", TIMEOUT),
        wb.send_prompt("from mac b", TIMEOUT)
    );
    let (ra, rb) = (ra.unwrap(), rb.unwrap());
    let typed = keys(&a);
    for (r, text) in [(&ra, "prompt:from mac a"), (&rb, "prompt:from mac b")] {
        match &r.receipt {
            Receipt::Delivered => {
                assert_eq!(typed.iter().filter(|k| *k == text).count(), 1, "{typed:?}")
            }
            Receipt::Refused { .. } => assert!(!typed.iter().any(|k| k == text), "{typed:?}"),
            other => panic!("{text}: {other:?}"),
        }
    }
    assert!(
        typed.iter().all(|k| k.starts_with("prompt:")),
        "only whole prompts: {typed:?}"
    );
    assert!(
        matches!(ra.receipt, Receipt::Delivered) || matches!(rb.receipt, Receipt::Delivered),
        "one of them is typed: {ra:?} {rb:?}"
    );
    wa.dismiss(&ra.command_id);
    wb.dismiss(&rb.command_id);

    // A plan request; both Macs answer it at once with different options:
    // exactly one answer is sent, the other is refused and presses nothing.
    let n = keys(&a).len();
    screen(&a, &plan(), Some(&idle()));
    status(&a, "working");
    status(&a, "done");
    let s = until(&wa, "A sees the request", |s| {
        s.live().is_some_and(|l| l.requests.len() == 1) && s.capabilities().allows(REQUEST_ANSWER)
    })
    .await;
    until(&wb, "B sees the request", |s| {
        s.live().is_some_and(|l| l.requests.len() == 1) && s.capabilities().allows(REQUEST_ANSWER)
    })
    .await;
    let req = s.live().unwrap().requests[0].clone();
    let (sa, sb) = tokio::join!(
        wa.answer(req.id.as_str(), "o1", None, Vec::new(), TIMEOUT),
        wb.answer(req.id.as_str(), "o3", None, Vec::new(), TIMEOUT)
    );
    let (ra, rb) = tokio::join!(settle(&wa, sa.unwrap()), settle(&wb, sb.unwrap()));
    let pressed = keys(&a)[n..].to_vec();
    // The loser hears the gate (`input_busy`: the other answer is being
    // pressed) or, when it came just after, that the request is gone.
    let lost = |r: &str| assert!(r == "input_busy" || r == "request_gone", "{r}");
    match (&ra, &rb) {
        (Receipt::Delivered, Receipt::Refused { reason, .. }) => {
            lost(reason);
            assert_eq!(pressed, ["enter"], "A's option 1 only");
        }
        (Receipt::Refused { reason, .. }, Receipt::Delivered) => {
            lost(reason);
            assert_eq!(pressed, ["down", "down", "enter"], "B's option 3 only");
        }
        other => panic!("exactly one answer is sent: {other:?}, keys {pressed:?}"),
    }
    until(&wa, "the request gone for A", |s| {
        s.live().is_some_and(|l| l.requests.is_empty())
    })
    .await;
    until(&wb, "the request gone for B", |s| {
        s.live().is_some_and(|l| l.requests.is_empty())
    })
    .await;

    agent.kill().unwrap();
    let _ = agent.wait();
    a.kill();
    ca.shutdown();
    cb.shutdown();
}
