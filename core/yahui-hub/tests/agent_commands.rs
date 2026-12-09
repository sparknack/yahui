//! The composer's slash commands and settings through a real hub with the
//! fake backend: `agent.commands` (the version-pinned table, the user's
//! skill files, the model / effort choices), a slash command typed as
//! written, an exit command refused, `setting.set` typed as the agent's
//! session-scoped command and confirmed on the screen, the status line in
//! the live state, and a session switch inside the TUI turning sending off
//! at once (`session_moved`).
//!
//! Real: source (binding, the Codex reader, the screen reader and status
//! line, capabilities, the journal), hub, client library. Simulated: the
//! agent (a process holding a Codex rollout open, as Codex does, and moving
//! to other threads on signal files: a sub-agent, `/new` before and after
//! the new thread's first prompt) and the terminal
//! (`fake.set_screen`: the screen after a typed command).

mod common;

use common::*;
use serde_json::json;
use std::time::Duration;
use yahui_client::{AgentWatch, AgentWatchEvent};
use yahui_protocol::agent::{
    ChatBinding, CommandBehavior, CommandOrigin, ConversationState, Receipt, SettingCategory, SwitchMethod, UnavailableReason,
    PROMPT_SUBMIT, SETTING_SET,
};
use yahui_protocol::MachineId;

fn screen_with(effort: &str) -> String {
    format!(
        "\x1b[0m\n\x1b[1m› \x1b[0m\x1b[2mAsk Codex to do anything\x1b[0m\n\n  GPT-6-Luna {effort} · Context 90% left · proj · main\n"
    )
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

fn typed(a: &Src) -> Vec<String> {
    a.call("fake.input_log", json!({}))
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .filter(|e| e["kind"] == "prompt")
        .map(|e| e["text"].as_str().unwrap().to_owned())
        .collect()
}

fn w_state(w: &AgentWatch) -> ConversationState {
    w.state().expect("loaded")
}

fn rollout(dir: &std::path::Path, sid: &str) -> std::path::PathBuf {
    let p = dir.join(format!("rollout-2026-11-26T00-00-00-{sid}.jsonl"));
    std::fs::write(
        &p,
        format!("{}\n", json!({"timestamp": "2026-11-26T00:00:00Z", "type": "session_meta", "payload": {"id": sid, "source": "cli", "cwd": "/w", "cli_version": "0.170.0"}})),
    )
    .unwrap();
    p
}

#[tokio::test(flavor = "multi_thread")]
#[cfg(target_os = "linux")]
async fn commands_settings_and_a_session_switch() {
    let w = World::new();
    let codex = w.root().join("codex");
    let dir = codex.join("sessions/2026/11/26");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        codex.join("models_cache.json"),
        json!({"models": [
            {"slug": "gpt-6-luna", "display_name": "GPT-6-Luna", "visibility": "list",
             "supported_reasoning_levels": [{"effort": "low", "description": "Fast"}, {"effort": "medium", "description": "Balanced"}]},
            {"slug": "gpt-6-sol", "display_name": "GPT-6-Sol", "visibility": "list", "supported_reasoning_levels": [{"effort": "medium"}]}
        ]})
        .to_string(),
    )
    .unwrap();
    let sid1 = "0199a0a0-0000-7000-8000-0000000c0d01";
    let sid2 = "0199a0a0-0000-7000-8000-0000000c0d02";
    let first = rollout(&dir, sid1);
    let second = dir.join(format!("rollout-2026-11-26T00-01-00-{sid2}.jsonl"));
    let sid3 = "0199a0a0-0000-7000-8000-0000000c0d03";
    let sub = dir.join(format!("rollout-2026-11-26T00-00-30-{sid3}.jsonl"));
    std::fs::create_dir_all(codex.join("thread-writer-locks")).unwrap();
    let lock2 = codex.join(format!("thread-writer-locks/{sid2}.lock"));
    let sig = |n: &str| w.root().join(n);
    // Codex as observed (0.170.0): it keeps the launch rollout held; a
    // sub-agent adds its own rollout (`parent_thread_id`, `source.subagent`);
    // `/new` adds a writer lock for the new thread, and its rollout once the
    // new thread's first prompt is sent, the launch one still held.
    let meta = |id: &str, extra: serde_json::Value| {
        let mut p = json!({"id": id, "source": "cli", "cwd": "/w", "cli_version": "0.170.0", "thread_source": "user"});
        for (k, v) in extra.as_object().unwrap() {
            p[k] = v.clone();
        }
        json!({"timestamp": "2026-11-26T00:01:00Z", "type": "session_meta", "payload": p}).to_string()
    };
    let w8 = |f: &str| format!("while [ ! -e \"${f}\" ]; do sleep 0.1; done");
    let script = format!(
        "exec 3>>\"$0\"; {}; printf '%s\\n' \"$7\" > \"$2\"; exec 5>>\"$2\"; {}; : > \"$4\"; exec 6>>\"$4\"; {}; printf '%s\\n' \"$8\" > \"$6\"; exec 4>>\"$6\"; exec sleep 300",
        w8("1"), w8("3"), w8("5")
    );
    let mut agent = std::process::Command::new("sh")
        .args([
            "-c",
            &script,
            first.to_str().unwrap(),
            sig("subagent").to_str().unwrap(),
            sub.to_str().unwrap(),
            sig("new").to_str().unwrap(),
            lock2.to_str().unwrap(),
            sig("first-prompt").to_str().unwrap(),
            second.to_str().unwrap(),
            &meta(sid3, json!({"source": {"subagent": {"thread_spawn": {"parent_thread_id": sid1, "depth": 1}}}, "parent_thread_id": sid1, "thread_source": "subagent"})),
            &meta(sid2, json!({})),
        ])
        .spawn()
        .unwrap();
    let src = w.source_env("A", &[("CODEX_HOME", codex.to_str().unwrap())]);
    let skill = src.dir.join("home/.agents/skills/release-notes");
    std::fs::create_dir_all(&skill).unwrap();
    std::fs::write(skill.join("SKILL.md"), "---\nname: release-notes\ndescription: Draft release notes\n---\nPRIVATE BODY\n").unwrap();
    let mut a = src.start();
    let ha = w.hub("HA", &a, &[]).start();
    let ctl = client(vec![ha.device("laptop", "control")]);
    let m = MachineId::from(a.machine_id());
    a.call("fake.set_screen", json!({"session": "main", "terminal_id": "term-1", "text": screen_with("low")}));
    a.call("fake.set_terminal", json!({"session": "main", "terminal_id": "term-1", "agent": "codex", "pid": agent.id(), "status": "idle"}));
    let v = wait_catalog(&ctl, m.as_str(), "bound", |v| v.state.terminals().any(|t| matches!(t.chat_binding, ChatBinding::Bound { .. }))).await;
    let t = v.state.terminals().find(|t| matches!(t.chat_binding, ChatBinding::Bound { .. })).unwrap().clone();
    let ChatBinding::Bound { conversation_id, .. } = t.chat_binding.clone() else { unreachable!() };
    let cw = ctl.watch_agent(&m, &conversation_id, None);
    let s = until(&cw, "idle caps", |s| s.capabilities().allows(PROMPT_SUBMIT) && s.capabilities().allows(SETTING_SET)).await;
    assert_eq!(s.conversation().agent.version.as_deref(), Some("0.170.0"), "the record's version");

    // The command list: the 0.170.0 table (verified: same version), the
    // user's skill (no body), no exit command; the settings from Codex's cache.
    let r = cw.commands().await.unwrap();
    assert_eq!((r.agent.as_str(), r.table_version.as_str(), r.running_version.as_deref()), ("codex", "0.170.0", Some("0.170.0")));
    let get = |t: &str| r.commands.iter().find(|c| c.text == t).unwrap_or_else(|| panic!("{t} missing"));
    assert_eq!(get("/model").behavior, CommandBehavior::Picker);
    assert!(get("/model").verified);
    assert_eq!(get("/new").behavior, CommandBehavior::SessionChange);
    assert_eq!(get("/status").behavior, CommandBehavior::Plain);
    assert!(!r.commands.iter().any(|c| c.text == "/quit" || c.text == "/exit"));
    let sk = get("$release-notes");
    assert_eq!((sk.origin, sk.description.as_deref()), (CommandOrigin::Skill, Some("Draft release notes")));
    assert!(!serde_json::to_string(&r).unwrap().contains("PRIVATE"));
    let effort = r.settings.iter().find(|x| x.category == SettingCategory::Effort).unwrap();
    assert_eq!(effort.switch, SwitchMethod::Command);
    assert_eq!(effort.options.iter().map(|o| o.value.as_str()).collect::<Vec<_>>(), ["low", "medium"]);
    let model = r.settings.iter().find(|x| x.category == SettingCategory::Model).unwrap();
    assert_eq!(model.options[0].label.as_deref(), Some("GPT-6-Luna"));

    // The status line is in the live state (the effort as shown).
    until(&cw, "shown", |s| s.live().is_some_and(|l| l.settings.iter().any(|x| x.category == SettingCategory::Effort && x.value == "low"))).await;

    // A plain command is typed as written; an exit command is refused.
    let sent = cw.send_prompt("/status", TIMEOUT).await.unwrap();
    assert_eq!(sent.receipt, Receipt::Delivered, "{sent:?}");
    let sent = cw.send_prompt("/quit", TIMEOUT).await.unwrap();
    assert_eq!(sent.receipt, Receipt::Refused { reason: "exits_agent".into(), message: sent.command.as_ref().unwrap().error.as_ref().unwrap().message.clone(), overridable: false, diagnosis: None });
    cw.dismiss(&sent.command_id);
    assert_eq!(typed(&a), ["/status"]);

    // Effort: the session-scoped command, confirmed on the screen.
    a.call("fake.set_screen", json!({"session": "main", "terminal_id": "term-1", "text": screen_with("low"), "after": screen_with("medium")}));
    let sent = cw.set_setting(SettingCategory::Effort, "medium", TIMEOUT).await.unwrap();
    let (rcpt, rec) = settle(&cw, sent).await;
    assert_eq!(rcpt, Receipt::Delivered, "{rec:?}");
    let res = rec.result.unwrap();
    assert_eq!((res["confirmed"].as_bool(), res["observed"].as_str(), res["from"].as_str()), (Some(true), Some("medium"), Some("screen")));
    assert_eq!(typed(&a).last().map(String::as_str), Some("/model --reasoning=medium"));
    until(&cw, "shown medium", |s| s.live().is_some_and(|l| l.settings.iter().any(|x| x.category == SettingCategory::Effort && x.value == "medium"))).await;
    // A value the agent does not offer: refused, nothing typed.
    let n = typed(&a).len();
    let (rcpt, _) = settle(&cw, cw.set_setting(SettingCategory::Effort, "ultra", TIMEOUT).await.unwrap()).await;
    assert!(matches!(&rcpt, Receipt::Refused { reason, .. } if reason == "setting_value_unknown"), "{rcpt:?}");
    assert_eq!(typed(&a).len(), n);
    assert!(until(&cw, "outbox", |_| true).await.capabilities().allows(SETTING_SET));

    // A sub-agent starts: its rollout is held too; sending stays on.
    std::fs::write(sig("subagent"), "").unwrap();
    tokio::time::sleep(Duration::from_secs(5)).await;
    let s = w_state(&cw);
    assert!(s.capabilities().allows(PROMPT_SUBMIT), "a sub-agent never moves the binding: {:?}", s.capabilities());

    // `/new` in the TUI: a writer lock for a thread with no record yet.
    // Yahui cannot place it: sending is off at once, use the terminal.
    std::fs::write(sig("new"), "").unwrap();
    let s = until(&cw, "unclear", |s| s.capabilities().reason(PROMPT_SUBMIT) == Some(UnavailableReason::SessionUnclear)).await;
    assert_eq!(s.capabilities().reason(SETTING_SET), Some(UnavailableReason::SessionUnclear));
    let (rcpt, _) = settle(&cw, cw.send_prompt("to which session?", TIMEOUT).await.unwrap()).await;
    assert!(matches!(&rcpt, Receipt::Refused { reason, .. } if reason == "session_unclear"), "{rcpt:?}");

    // The new thread's first prompt (typed in the terminal) writes its
    // rollout: a top-level thread newer than the launch one. The chat stays
    // on the launch session and says the agent moved.
    std::fs::write(sig("first-prompt"), "").unwrap();
    let s = until(&cw, "moved", |s| s.capabilities().reason(PROMPT_SUBMIT) == Some(UnavailableReason::SessionMoved)).await;
    assert_eq!(s.capabilities().reason(SETTING_SET), Some(UnavailableReason::SessionMoved));
    assert_eq!(s.conversation().id, conversation_id, "still the launch session");
    let (rcpt, _) = settle(&cw, cw.send_prompt("to the old session?", TIMEOUT).await.unwrap()).await;
    assert!(matches!(&rcpt, Receipt::Refused { reason, .. } if reason == "session_moved"), "{rcpt:?}");
    assert!(!typed(&a).iter().any(|t| t == "to the old session?" || t == "to which session?"));

    agent.kill().unwrap();
    let _ = agent.wait();
    a.kill();
    ctl.shutdown();
}
