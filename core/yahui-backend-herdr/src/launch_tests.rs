//! `Session::launch_agent` and `Session::launch_input` against a scripted
//! Herdr JSON API: what `agent.start` is called with, the name moving on
//! when it is taken, a pane whose shell is not idle asked again until the
//! deadline, and nothing sent twice. Also the probe against the same API:
//! the version its pong names.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use herdr_client::SessionSockets;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixListener;
use yahui_protocol::ApiError;
use yahui_source::backend::{AgentInput, EventSink, LaunchLine, Liveness};

use crate::session::{pong_version, Session, SessionConfig};

const PANE: &str = "w1:p1";
const TERM: &str = "term_1";

fn snapshot(pane_agent: Option<&str>, status: &str, names: &[&str]) -> Value {
    let agents: Vec<Value> = names
        .iter()
        .enumerate()
        .map(|(i, n)| {
            json!({"terminal_id": format!("term_other{i}"), "name": n, "agent": "claude", "agent_status": "idle",
                   "workspace_id": "w2", "tab_id": "w2:t1", "pane_id": format!("w2:p{}", i + 1), "focused": false, "revision": 0})
        })
        .collect();
    let mut pane = json!({"agent_status": "unknown", "cwd": "/", "focused": true, "pane_id": PANE, "revision": 0,
                          "tab_id": "w1:t1", "terminal_id": TERM, "workspace_id": "w1"});
    if let Some(a) = pane_agent {
        pane["agent"] = json!(a);
        pane["agent_status"] = json!(status);
    }
    json!({
        "agents": agents, "focused_pane_id": PANE, "focused_tab_id": "w1:t1", "focused_workspace_id": "w1",
        "layouts": [], "protocol": 22, "version": "0.9.5", "panes": [pane], "tabs": [], "workspaces": []
    })
}

struct Fake {
    _dir: tempfile::TempDir,
    sockets: SessionSockets,
    /// Every call but `ping` and `session.snapshot`: (method, params).
    log: Arc<Mutex<Vec<(String, Value)>>>,
}

impl Fake {
    fn calls(&self, method: &str) -> Vec<Value> {
        self.log.lock().unwrap().iter().filter(|(m, _)| m == method).map(|(_, p)| p.clone()).collect()
    }
}

fn herdr_error(code: &str) -> Value {
    json!({"error": {"code": code, "message": format!("scripted {code}")}})
}

/// A Herdr JSON API: `ping`, `session.snapshot` (the pane showing `TERM`,
/// running `pane_agent`, and other agents named `names`), `pane.send_input`
/// (accepted), and `agent.start` answering with `starts` in order (the last
/// one repeated; `Value::Null` hangs up without an answer).
async fn fake(pane_agent: Option<&'static str>, names: &'static [&'static str], starts: Vec<Value>) -> Fake {
    fake_with(pane_agent, "idle", names, starts).await
}

/// [`fake`] with the pane's agent reported `status`; `agent.prompt`
/// refuses `agent_blocked` while it is `blocked` (Herdr checks before it
/// writes), `agent.send_keys` is accepted whatever the status.
async fn fake_with(pane_agent: Option<&'static str>, status: &'static str, names: &'static [&'static str], starts: Vec<Value>) -> Fake {
    let dir = tempfile::Builder::new().prefix("ybl").tempdir_in("/tmp").unwrap();
    let sockets = SessionSockets { api: dir.path().join("api.sock"), client: dir.path().join("client.sock") };
    let api = UnixListener::bind(&sockets.api).unwrap();
    let log = Arc::new(Mutex::new(Vec::new()));
    let starts = Arc::new(Mutex::new(VecDeque::from(starts)));
    let calls = log.clone();
    tokio::spawn(async move {
        while let Ok((s, _)) = api.accept().await {
            let (calls, starts) = (calls.clone(), starts.clone());
            tokio::spawn(async move {
                let (r, mut w) = s.into_split();
                let mut line = String::new();
                BufReader::new(r).read_line(&mut line).await.unwrap();
                let req: Value = serde_json::from_str(&line).unwrap();
                let method = req["method"].as_str().unwrap().to_owned();
                let reply = match method.as_str() {
                    "ping" => json!({"result": {"type": "pong", "version": "0.9.5", "protocol": 22}}),
                    "session.snapshot" => {
                        json!({"result": {"type": "session_snapshot", "snapshot": snapshot(pane_agent, status, names)}})
                    }
                    "pane.send_input" | "pane.send_text" | "agent.send_keys" => json!({"result": {"type": "ok"}}),
                    "agent.prompt" if status == "blocked" => herdr_error("agent_blocked"),
                    "agent.prompt" => json!({"result": {"type": "agent_prompted"}}),
                    "agent.start" => {
                        let mut q = starts.lock().unwrap();
                        if q.len() > 1 {
                            q.pop_front().unwrap()
                        } else {
                            q.front().cloned().unwrap()
                        }
                    }
                    other => panic!("unexpected method {other}"),
                };
                if method != "ping" && method != "session.snapshot" {
                    calls.lock().unwrap().push((method, req["params"].clone()));
                }
                if reply.is_null() {
                    return;
                }
                let mut resp = reply;
                resp["id"] = req["id"].clone();
                w.write_all(format!("{resp}\n").as_bytes()).await.unwrap();
            });
        }
    });
    Fake { _dir: dir, sockets, log }
}

fn session(sockets: &SessionSockets) -> Arc<Session> {
    let s = Session::new(SessionConfig { name: "default".into(), sockets: sockets.clone(), reconcile: Duration::from_secs(30) });
    s.set_online_for_test("e1");
    s
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap()
}

fn started() -> Value {
    json!({"result": {"type": "agent_started", "argv": ["claude"], "agent": {
        "terminal_id": TERM, "name": "claude", "agent": "claude", "agent_status": "unknown",
        "workspace_id": "w1", "tab_id": "w1:t1", "pane_id": PANE, "focused": true, "revision": 1}}})
}

fn line(agent: &str, args: &[&str]) -> LaunchLine {
    LaunchLine {
        agent: agent.to_owned(),
        args: args.iter().map(|a| (*a).to_owned()).collect(),
        command: std::iter::once(agent).chain(args.iter().copied()).collect::<Vec<_>>().join(" "),
    }
}

fn detail(e: &ApiError, key: &str) -> Option<String> {
    e.details.as_ref().and_then(|d| d.get(key)).and_then(|v| v.as_str()).map(str::to_owned)
}

fn soon() -> Instant {
    Instant::now() + Duration::from_secs(5)
}

/// `agent.start` gets the agent's Herdr kind, the pane and the arguments
/// (Herdr types its own executable); the name is the kind, or the next
/// free `kind-N`, and moves on when Herdr finds it taken since the
/// snapshot.
#[test]
fn the_name_is_the_first_free_one() {
    runtime().block_on(async {
        let f = fake(None, &["claude", "codex"], vec![herdr_error("agent_name_taken"), started()]).await;
        session(&f.sockets).launch_agent("e1", TERM, &line("claude", &["--dangerously-skip-permissions"]), soon()).await.unwrap();
        let calls = f.calls("agent.start");
        assert_eq!(calls.len(), 2);
        assert_eq!(
            calls[0],
            json!({"name": "claude-2", "kind": "claude", "pane_id": PANE, "args": ["--dangerously-skip-permissions"]})
        );
        assert_eq!(calls[1]["name"], "claude-3");

        let f = fake(None, &[], vec![started()]).await;
        session(&f.sockets).launch_agent("e1", TERM, &line("codex", &[]), soon()).await.unwrap();
        assert_eq!(f.calls("agent.start"), [json!({"name": "codex", "kind": "codex", "pane_id": PANE, "args": []})]);
    });
}

/// A pane whose shell is not idle yet is asked again until it is; past
/// the deadline the launch is refused `terminal_busy` (nothing typed).
#[test]
fn a_busy_pane_is_asked_again_until_the_deadline() {
    runtime().block_on(async {
        let busy = || herdr_error("agent_pane_busy");
        let f = fake(None, &[], vec![busy(), busy(), started()]).await;
        session(&f.sockets).launch_agent("e1", TERM, &line("claude", &[]), soon()).await.unwrap();
        assert_eq!(f.calls("agent.start").len(), 3);

        let f = fake(None, &[], vec![busy()]).await;
        let t0 = Instant::now();
        let e = session(&f.sockets)
            .launch_agent("e1", TERM, &line("claude", &[]), t0 + Duration::from_millis(700))
            .await
            .unwrap_err();
        assert_eq!(e.code.as_str(), "capability_unavailable");
        assert_eq!(detail(&e, "reason").as_deref(), Some("terminal_busy"));
        assert_eq!(detail(&e, "herdr_code").as_deref(), Some("agent_pane_busy"));
        assert!(t0.elapsed() < Duration::from_millis(1500));
        let n = f.calls("agent.start").len();
        assert!((2..=5).contains(&n), "{n} attempts");
    });
}

/// An answer that never comes: the command line may have been typed
/// (`outcome_unknown`), and it is not sent again.
#[test]
fn a_lost_answer_is_not_sent_again() {
    runtime().block_on(async {
        let f = fake(None, &[], vec![Value::Null]).await;
        let e = session(&f.sockets).launch_agent("e1", TERM, &line("claude", &[]), soon()).await.unwrap_err();
        assert_eq!(e.code.as_str(), "outcome_unknown");
        assert_eq!(f.calls("agent.start").len(), 1);
    });
}

/// Refused before anything is sent: another epoch, a terminal no pane
/// shows, an agent Herdr cannot start.
#[test]
fn refusals_send_nothing() {
    runtime().block_on(async {
        let f = fake(None, &[], vec![started()]).await;
        let s = session(&f.sockets);
        assert_eq!(s.launch_agent("e0", TERM, &line("claude", &[]), soon()).await.unwrap_err().code.as_str(), "target_stale");
        assert_eq!(s.launch_agent("e1", "term_9", &line("claude", &[]), soon()).await.unwrap_err().code.as_str(), "target_stale");
        let e = s.launch_agent("e1", TERM, &line("gemini", &[]), soon()).await.unwrap_err();
        assert_eq!((e.code.as_str(), detail(&e, "reason").as_deref()), ("command_not_supported", Some("agent_unknown")));
        assert!(f.calls("agent.start").is_empty());
    });
}

/// Input to an agent being started goes through the pane input even when
/// Herdr already reports the agent (its agent methods refuse while its
/// own launch tracking is pending): the text, then the submit key.
#[test]
fn launch_input_is_the_pane_input() {
    runtime().block_on(async {
        let f = fake(Some("claude"), &[], vec![started()]).await;
        let s = session(&f.sockets);
        s.launch_input(TERM, AgentInput::Prompt { text: "hello".into(), submit_key: "enter" }).await.unwrap();
        s.launch_input(TERM, AgentInput::Key { key: "down" }).await.unwrap();
        assert_eq!(
            f.calls("pane.send_input"),
            [
                json!({"pane_id": PANE, "text": "hello"}),
                json!({"pane_id": PANE, "keys": ["enter"]}),
                json!({"pane_id": PANE, "keys": ["down"]}),
            ]
        );
    });
}

/// A prompt goes only through Herdr's `agent.prompt`, whose blocked
/// check is the guard against a dialog that opened after the source's last
/// read: refused with nothing written while Herdr reports the agent
/// `blocked`, never typed through the pane input around it. A key goes
/// through `agent.send_keys` whatever the status (a stop, an answer). A
/// pane where Herdr detects no agent takes keys and pastes through the
/// pane input, and refuses a prompt with nothing written.
#[test]
fn a_prompt_is_never_typed_around_herdrs_blocked_check() {
    runtime().block_on(async {
        let prompt = || AgentInput::Prompt { text: "hello".into(), submit_key: "enter" };
        let f = fake_with(Some("codex"), "blocked", &[], vec![started()]).await;
        let s = session(&f.sockets);
        let e = s.agent_input(TERM, prompt()).await.unwrap_err();
        assert_eq!(detail(&e, "reason").as_deref(), Some("at_terminal_prompt"));
        s.agent_input(TERM, AgentInput::Key { key: "esc" }).await.unwrap();
        assert_eq!(f.calls("agent.prompt"), [json!({"target": PANE, "text": "hello"})]);
        assert_eq!(f.calls("agent.send_keys"), [json!({"target": PANE, "keys": ["esc"]})]);
        assert!(f.calls("pane.send_input").is_empty(), "nothing through the pane input");

        let f = fake_with(None, "unknown", &[], vec![started()]).await;
        let s = session(&f.sockets);
        let e = s.agent_input(TERM, prompt()).await.unwrap_err();
        assert_eq!(detail(&e, "reason").as_deref(), Some("not_ready"));
        s.agent_input(TERM, AgentInput::Paste { text: "hello".into() }).await.unwrap();
        s.agent_input(TERM, AgentInput::Key { key: "enter" }).await.unwrap();
        assert!(f.calls("agent.prompt").is_empty());
        assert_eq!(f.calls("pane.send_input"), [json!({"pane_id": PANE, "text": "hello"}), json!({"pane_id": PANE, "keys": ["enter"]})]);
    });
}

/// A picker's search text is written as literal bytes (`pane.send_text`),
/// with or without a detected agent: agy's search box ignores the
/// bracketed paste `pane.send_input {text}` writes.
#[test]
fn literal_text_is_herdrs_raw_text_never_a_paste() {
    runtime().block_on(async {
        for agent in [Some("agy"), None] {
            let f = fake_with(agent, "idle", &[], vec![started()]).await;
            let s = session(&f.sockets);
            s.agent_input(TERM, AgentInput::Text { text: "router/codex/gpt-6-luna:medium".into() }).await.unwrap();
            assert_eq!(f.calls("pane.send_text"), [json!({"pane_id": PANE, "text": "router/codex/gpt-6-luna:medium"})], "{agent:?}");
            assert!(f.calls("pane.send_input").is_empty() && f.calls("agent.prompt").is_empty(), "{agent:?}");
        }
    });
}

/// A launch made for a latency trace: each Herdr call it makes is a step
/// of the trace (`herdr.<method>`); untraced, none is recorded.
#[test]
fn a_traced_launch_reports_its_herdr_calls_as_steps() {
    use yahui_source::trace::{scope, Traces};
    runtime().block_on(async {
        let f = fake(None, &["claude"], vec![herdr_error("agent_name_taken"), started()]).await;
        let traces = Traces::new();
        let id = yahui_protocol::ids::TraceId::new("5f0c2a9e41d87b36");
        let ctx = traces.arrive("c1", &id, &json!({})).unwrap();
        scope(Some(ctx.clone()), session(&f.sockets).launch_agent("e1", TERM, &line("claude", &[]), soon())).await.unwrap();
        let steps = ctx.finish(None).steps;
        let starts: Vec<_> = steps.iter().filter(|s| s.op == "herdr.agent.start").collect();
        assert_eq!(starts.len(), 2, "{steps:?}");
        assert_eq!(starts[0].code.as_deref(), Some("agent_name_taken"));
        assert_eq!(starts[1].code, None);

        let f = fake(None, &[], vec![started()]).await;
        session(&f.sockets).launch_agent("e1", TERM, &line("claude", &[]), soon()).await.unwrap();
        assert!(ctx.finish(None).steps.is_empty(), "untraced");
    });
}

/// The version in a pong: any non-empty string; none when it is missing,
/// empty or not a string.
#[test]
fn the_version_a_pong_names() {
    let pong = |v: Value| json!({"id": "yahui-probe", "result": {"type": "pong", "version": v, "protocol": 22}});
    assert_eq!(pong_version(&pong(json!("0.9.5"))).as_deref(), Some("0.9.5"));
    assert_eq!(pong_version(&pong(json!("0.9.5-preview.12"))).as_deref(), Some("0.9.5-preview.12"));
    assert_eq!(pong_version(&pong(json!(""))), None);
    assert_eq!(pong_version(&pong(json!(22))), None);
    assert_eq!(pong_version(&json!({"id": "yahui-probe", "result": {"type": "pong", "protocol": 22}})), None);
}

/// The version Herdr's pong names is the runtime's backend version. A
/// different one is a runtime change; a probe that fails turns the runtime
/// stale and keeps the version.
#[test]
fn the_runtime_reports_the_version_of_herdrs_pong() {
    runtime().block_on(async {
        let f = fake(None, &[], vec![started()]).await;
        let s = Session::new(SessionConfig { name: "default".into(), sockets: f.sockets.clone(), reconcile: Duration::from_secs(30) });
        let sink = EventSink::new();
        let _ = s.sink.set(sink.clone());
        // A receiver, as the engine's first `info()` holds one: the probe's
        // `send` is lost while nobody listens, and `info()` then waits 3 s.
        let _probed = s.probed.subscribe();
        let (inst, version) = s.probe().await.unwrap();
        assert_eq!(version.as_deref(), Some("0.9.5"));
        s.on_probe_ok(inst.clone(), version);
        let info = s.info().await;
        assert_eq!((info.liveness, info.backend_version.as_deref()), (Liveness::Online, Some("0.9.5")));
        assert!(sink.take().runtimes);

        s.on_probe_ok(inst.clone(), Some("0.9.5".into()));
        assert!(!sink.take().runtimes, "nothing changed");
        s.on_probe_ok(inst, Some("0.9.6".into()));
        assert!(sink.take().runtimes, "a different version");
        assert_eq!(s.info().await.backend_version.as_deref(), Some("0.9.6"));

        s.on_probe_failed(&std::io::Error::other("gone"));
        let info = s.info().await;
        assert_eq!((info.liveness, info.backend_version.as_deref()), (Liveness::Stale, Some("0.9.6")));
    });
}
