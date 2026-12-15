//! Starting an agent in a terminal's shell through a real hub with the fake
//! backend: the installed agents a login shell finds (`Runtime.launchers`),
//! `agent.launch` typing the command line, the launch's states on the
//! terminal (`starting` → `asking` → `starting` → `ready`), `launch.answer`
//! and `launch.send`, a declined confirmation ending the launch, a command
//! the shell does not find, and the hand-over to the session binding.
//!
//! Real: source (the installed-agent probe in a login shell, the launch
//! watcher with the adapters' screen readers, the verified keys of an
//! answer, the binder, the journal), hub, client library. Simulated: the
//! terminal (`fake.set_screen`: what the agent draws; `fake.set_terminal
//! {busy}`: a program in the foreground, then the shell back) and, for the
//! hand-over, the agent (a process holding a Codex rollout open).

mod common;

use common::*;
use serde_json::{json, Value};
use yahui_client::Client;
use yahui_protocol::agent::{LaunchReason, LaunchState, OptionKind, TerminalLaunch};
use yahui_protocol::command::{AgentLaunch, Command, LaunchAnswer, LaunchSend, ManagementCommand};
use yahui_protocol::{MachineId, RuntimeId, TerminalId};

const PROMPT: &str = "user@machine-a app %";

/// What a Claude Code launch types: the executable and the settings for
/// this launch that switch its feedback surveys off.
const CLAUDE: &str = r#"claude --settings '{"env":{"CLAUDE_CODE_DISABLE_FEEDBACK_SURVEY":"1"}}'"#;

fn claude_trust() -> &'static str {
    include_str!("../../yahui-agents/tests/fixtures/screens/claude/folder-trust.txt")
}

fn claude_idle() -> &'static str {
    include_str!("../../yahui-agents/tests/fixtures/screens/claude/idle-empty.txt")
}

/// A source whose login shell (`/bin/sh`, with a home of its own) finds
/// `agents` as executables its startup file puts on `PATH`.
fn source_with_agents(w: &World, name: &str, agents: &[&str], env: &[(&str, &str)]) -> Src {
    let bin = w.root().join(format!("bin-{name}"));
    std::fs::create_dir_all(&bin).unwrap();
    for a in agents {
        let exe = bin.join(a);
        std::fs::write(&exe, "#!/bin/sh\nexit 0\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let home = w.root().join(format!("src-{name}/home"));
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join(".profile"), format!("echo startup noise\nPATH=\"{}:$PATH\"; export PATH\n", bin.display())).unwrap();
    let mut all = vec![("SHELL", "/bin/sh"), ("PATH", "/usr/bin:/bin")];
    all.extend_from_slice(env);
    w.source_env(name, &all).start()
}

struct Launching {
    ctl: Client,
    m: MachineId,
    rt: RuntimeId,
    /// Public IDs of `main`'s term-1 and term-2.
    terms: Vec<TerminalId>,
}

impl Launching {
    async fn new(ctl: Client, a: &Src) -> Launching {
        let m = MachineId::from(a.machine_id());
        let v = wait_catalog(&ctl, m.as_str(), "launchers", |v| {
            v.state.runtimes().any(|r| r.session_name == "main" && !r.launchers.is_empty())
        })
        .await;
        let rt = v.state.runtimes().find(|r| r.session_name == "main").unwrap().id.clone();
        let terms = tab_terminals(&v.state, &tab_by_label(&v.state, "main", "edit"));
        Launching { ctl, m, rt, terms }
    }

    fn launchers(&self) -> Vec<String> {
        let v = self.ctl.catalog(&self.m).unwrap();
        v.state.runtime(self.rt.as_str()).unwrap().launchers.iter().map(|l| l.agent.clone()).collect()
    }

    async fn submit(&self, c: ManagementCommand) -> Command {
        self.ctl.submit(&self.m, &self.rt, c, TIMEOUT).await.unwrap_or_else(|e| panic!("submit: {e}")).command
    }

    async fn launch(&self, t: usize, agent: &str, yolo: bool) -> Command {
        self.submit(ManagementCommand::AgentLaunch(AgentLaunch { terminal_id: self.terms[t].clone(), agent: agent.into(), yolo })).await
    }

    async fn answer(&self, t: usize, l: &TerminalLaunch, request: &str, option: &str) -> Command {
        self.submit(ManagementCommand::LaunchAnswer(LaunchAnswer {
            terminal_id: self.terms[t].clone(),
            launch_id: l.id.clone(),
            request_id: request.into(),
            option_id: option.into(),
        }))
        .await
    }

    /// Waits for terminal `t`'s launch to satisfy `f`.
    async fn until(&self, t: usize, what: &str, f: impl Fn(Option<&TerminalLaunch>) -> bool) -> Option<TerminalLaunch> {
        let id = self.terms[t].clone();
        let v = wait_catalog(&self.ctl, self.m.as_str(), what, |v| v.state.terminal(id.as_str()).is_some_and(|t| f(t.launch.as_ref()))).await;
        v.state.terminal(id.as_str()).unwrap().launch.clone()
    }
}

fn reason(c: &Command) -> String {
    assert_eq!(c.state.as_str(), "failed", "{c:?}");
    c.error.as_ref().and_then(|e| e.details.as_ref()).and_then(|d| d["reason"].as_str()).unwrap_or_default().to_owned()
}

fn screen(a: &Src, term: &str, text: &str, after: Option<&str>) {
    let mut p = json!({"session": "main", "terminal_id": term, "text": text});
    if let Some(x) = after {
        p["after"] = json!(x);
    }
    a.call("fake.set_screen", p);
}

fn shell_back(a: &Src, term: &str) {
    a.call("fake.set_terminal", json!({"session": "main", "terminal_id": term, "busy": false}));
}

fn typed(a: &Src) -> Vec<Value> {
    a.call("fake.exec_log", json!({})).as_array().unwrap().iter().filter(|e| e["kind"] == "agent.launch").map(|e| e["input"].clone()).collect()
}

fn keys(a: &Src) -> Vec<String> {
    a.call("fake.input_log", json!({}))
        .as_array()
        .unwrap()
        .iter()
        .map(|e| if e["kind"] == "key" { e["key"].as_str().unwrap().to_owned() } else { format!("prompt:{}", e["text"].as_str().unwrap()) })
        .collect()
}

/// starting → asking → (answered) starting → ready → a message typed; a
/// declined confirmation removes the launch once the shell is back; a
/// command the shell does not find is final until a new launch replaces
/// it; what the source cannot start is refused with nothing typed.
#[tokio::test(flavor = "multi_thread")]
async fn a_launch_through_the_hub() {
    let w = World::new();
    let a = source_with_agents(&w, "A", &["claude"], &[]);
    let ha = w.hub("HA", &a, &[]).start();
    let l = Launching::new(client(vec![ha.device("laptop", "control")]), &a).await;
    // The login shell found the installed agent and nothing else.
    assert_eq!(l.launchers(), ["claude"]);

    // Not installed here: refused, nothing typed.
    assert_eq!(reason(&l.launch(0, "codex", false).await), "agent_unknown");
    assert!(typed(&a).is_empty());

    // Typed after the shell's prompt; starting at once.
    screen(&a, "term-1", PROMPT, None);
    let c = l.launch(0, "claude", true).await;
    assert_eq!(c.state.as_str(), "submitted", "{c:?}");
    let t = typed(&a);
    assert_eq!(t.len(), 1);
    assert_eq!(t[0]["command"], format!("{CLAUDE} --dangerously-skip-permissions"));
    let first = l.until(0, "starting", |x| x.is_some_and(|x| x.state == LaunchState::Starting)).await.unwrap();
    assert_eq!(first.agent, "claude");
    assert_eq!(reason(&l.launch(0, "claude", false).await), "launch_active");

    // The folder trust: asking, with one decline.
    screen(&a, "term-1", claude_trust(), Some(""));
    let asking = l.until(0, "asking", |x| x.is_some_and(|x| x.state.word() == "asking")).await.unwrap();
    let LaunchState::Asking { ask } = &asking.state else { unreachable!() };
    assert_eq!(ask.options.iter().filter(|o| o.kind == OptionKind::Decline).count(), 1);
    let yes = ask.options.iter().find(|o| o.kind != OptionKind::Decline).unwrap().id.clone();
    // A request that is not the shown one: nothing pressed.
    assert_eq!(reason(&l.answer(0, &asking, "rq_other", yes.as_str()).await), "request_changed");
    assert!(keys(&a).is_empty());
    // Answered by verified keys; starting again.
    let c = l.answer(0, &asking, ask.id.as_str(), yes.as_str()).await;
    assert_eq!(c.state.as_str(), "submitted", "{c:?}");
    assert_eq!(c.result.as_ref().unwrap()["confirmed"], true);
    assert_eq!(keys(&a).last().map(String::as_str), Some("enter"));
    l.until(0, "starting again", |x| x.is_some_and(|x| x.state == LaunchState::Starting)).await;

    // The input box: ready; a message goes in.
    screen(&a, "term-1", claude_idle(), None);
    let ready = l.until(0, "ready", |x| x.is_some_and(|x| x.state == LaunchState::Ready)).await.unwrap();
    assert_eq!(ready.id, first.id);
    let c = l
        .submit(ManagementCommand::LaunchSend(LaunchSend { terminal_id: l.terms[0].clone(), launch_id: ready.id.clone(), text: "hello".into(), force: false }))
        .await;
    assert_eq!(c.state.as_str(), "submitted", "{c:?}");
    assert_eq!(keys(&a).last().map(String::as_str), Some("prompt:hello"));

    // Declined in term-2: the agent exits; the launch goes when the shell is back.
    screen(&a, "term-2", PROMPT, None);
    assert_eq!(l.launch(1, "claude", false).await.state.as_str(), "submitted");
    screen(&a, "term-2", claude_trust(), Some(&format!("{PROMPT} {CLAUDE}\n{PROMPT}")));
    let asking = l.until(1, "asking", |x| x.is_some_and(|x| x.state.word() == "asking")).await.unwrap();
    let LaunchState::Asking { ask } = &asking.state else { unreachable!() };
    let no = ask.options.iter().find(|o| o.kind == OptionKind::Decline).unwrap().id.clone();
    assert_eq!(l.answer(1, &asking, ask.id.as_str(), no.as_str()).await.state.as_str(), "submitted");
    shell_back(&a, "term-2");
    l.until(1, "removed", |x| x.is_none()).await;

    // The shell has no such command: final, with the shell's line.
    screen(&a, "term-2", PROMPT, None);
    assert_eq!(l.launch(1, "claude", false).await.state.as_str(), "submitted");
    screen(&a, "term-2", &format!("{PROMPT} {CLAUDE}\nsh: claude: command not found\n{PROMPT}"), None);
    shell_back(&a, "term-2");
    let nf = l.until(1, "not found", |x| x.is_some_and(|x| x.state.is_final())).await.unwrap();
    assert_eq!(
        nf.state,
        LaunchState::NeedsTerminal { reason: LaunchReason::CommandNotFound, detail: Some("sh: claude: command not found".into()), overridable: false, diagnosis: None }
    );
    // A new launch replaces it.
    screen(&a, "term-2", PROMPT, None);
    let c = l.launch(1, "claude", false).await;
    assert_eq!(c.state.as_str(), "submitted", "{c:?}");
    let again = l.until(1, "replaced", |x| x.is_some_and(|x| x.state == LaunchState::Starting)).await.unwrap();
    assert_ne!(again.id, nf.id);
    assert_eq!(typed(&a).len(), 4);
}

/// The binder binds the started agent's session: the launch leaves the
/// terminal in the same catalog change. Linux: the Codex binding needs the
/// holder's open files.
#[tokio::test(flavor = "multi_thread")]
#[cfg(target_os = "linux")]
async fn the_launch_hands_over_to_the_binding() {
    use yahui_protocol::agent::ChatBinding;
    let w = World::new();
    let codex = w.root().join("codex");
    let dir = codex.join("sessions/2026/12/07");
    std::fs::create_dir_all(&dir).unwrap();
    let sid = "0199a0a0-0000-7000-8000-0000000c0de1";
    let rollout = dir.join(format!("rollout-2026-12-07T00-00-00-{sid}.jsonl"));
    std::fs::write(
        &rollout,
        format!("{}\n", json!({"timestamp": "2026-12-07T00:00:00Z", "type": "session_meta", "payload": {"id": sid, "source": "cli", "cwd": "/w", "cli_version": "0.170.0"}})),
    )
    .unwrap();
    let a = source_with_agents(&w, "A", &["codex"], &[("CODEX_HOME", codex.to_str().unwrap())]);
    let ha = w.hub("HA", &a, &[]).start();
    let l = Launching::new(client(vec![ha.device("laptop", "control")]), &a).await;
    screen(&a, "term-1", PROMPT, None);
    assert_eq!(l.launch(0, "codex", false).await.state.as_str(), "submitted");
    l.until(0, "starting", |x| x.is_some()).await;

    // Codex runs (a process holding its rollout open): bound, and the launch is gone in that change.
    let mut agent = std::process::Command::new("sh").args(["-c", "exec 3>>\"$0\"; exec sleep 300", rollout.to_str().unwrap()]).spawn().unwrap();
    a.call("fake.set_terminal", json!({"session": "main", "terminal_id": "term-1", "agent": "codex", "pid": agent.id(), "status": "idle"}));
    let id = l.terms[0].clone();
    let v = wait_catalog(&l.ctl, l.m.as_str(), "bound", |v| v.state.terminal(id.as_str()).is_some_and(|t| matches!(t.chat_binding, ChatBinding::Bound { .. }))).await;
    assert!(v.state.terminal(id.as_str()).unwrap().launch.is_none(), "bound with the launch still shown");
    let _ = agent.kill();
    let _ = agent.wait();
}
