//! Test Run through the real source: the fake backend with a recording,
//! the engine, the binder and the agent service, spoken to over the source's
//! own JSON-RPC connection (as the hub does).

use super::*;
use crate::agent::AgentConfig;
use crate::backend::Backend;
use crate::engine::{Engine, EngineConfig};
use crate::ids::IdDeriver;
use crate::journal::Journal;
use crate::server::{ControlMethods, Source, SourceConfig};
use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream, WriteHalf};
use tokio::sync::mpsc;
use yahui_agents::binding::Env;
use yahui_agents::screen::{answer_steps, arrows_for, AnswerStep, Screen};
use yahui_protocol::MachineId;

const TIMEOUT: Duration = Duration::from_secs(20);

/// One JSON-RPC connection to the source.
struct Conn {
    wr: WriteHalf<DuplexStream>,
    rx: mpsc::UnboundedReceiver<Value>,
    next: u64,
    /// Notifications taken while waiting for an answer.
    events: Vec<Value>,
}

impl Conn {
    fn open(source: &Arc<Source>) -> Conn {
        let (a, b) = tokio::io::duplex(1 << 20);
        tokio::spawn(source.clone().serve(b));
        let (mut rd, wr) = tokio::io::split(a);
        let (tx, rx) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            loop {
                let mut h = [0u8; 4];
                if rd.read_exact(&mut h).await.is_err() {
                    return;
                }
                let mut b = vec![0u8; u32::from_be_bytes(h) as usize];
                if rd.read_exact(&mut b).await.is_err() {
                    return;
                }
                if tx.send(serde_json::from_slice::<Value>(&b).unwrap()).is_err() {
                    return;
                }
            }
        });
        Conn { wr, rx, next: 0, events: Vec::new() }
    }

    async fn call(&mut self, method: &str, params: Value) -> Result<Value, Value> {
        self.next += 1;
        let id = format!("r{}", self.next);
        let frame = yahui_protocol::frame::encode_message(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})).unwrap();
        self.wr.write_all(&frame).await.unwrap();
        loop {
            let m = tokio::time::timeout(TIMEOUT, self.rx.recv()).await.expect("an answer in time").expect("connection open");
            if m["id"] == id.as_str() {
                return match m.get("error") {
                    Some(e) => Err(e.clone()),
                    None => Ok(m["result"].clone()),
                };
            }
            if m.get("method").is_some() {
                self.events.push(m);
            }
        }
    }

    async fn ok(&mut self, method: &str, params: Value) -> Value {
        self.call(method, params).await.unwrap_or_else(|e| panic!("{method}: {e}"))
    }

    /// The next `watch.event` of type `kind` (earlier ones taken too).
    async fn event(&mut self, kind: &str) -> Value {
        let deadline = tokio::time::Instant::now() + TIMEOUT;
        loop {
            if let Some(i) = self.events.iter().position(|e| e["params"]["type"] == kind) {
                let e = self.events.remove(i);
                self.events.drain(..i);
                return e;
            }
            let m = tokio::time::timeout_at(deadline, self.rx.recv()).await.unwrap_or_else(|_| panic!("no {kind} in time")).expect("connection open");
            self.events.push(m);
        }
    }
}

struct Rig {
    _dir: tempfile::TempDir,
    fb: Arc<FakeBackend>,
    source: Arc<Source>,
    machine: MachineId,
}

async fn rig() -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let home = std::fs::canonicalize(dir.path()).unwrap().join("home");
    FsSink::prepare(&home).unwrap();
    let fb = FakeBackend::open_testrun(&home).unwrap();
    let machine = MachineId::from("m_t");
    let engine = Engine::new(
        Arc::new(IdDeriver::new(&[3; 32], machine.clone())),
        fb.clone(),
        "c_test".into(),
        EngineConfig { min_refresh_interval: Duration::ZERO, watch_queue_bytes: 1 << 20, home: Some(home.to_string_lossy().into_owned()) },
    );
    engine.refresh_all().await;
    tokio::spawn(engine.clone().run());
    let cfg = SourceConfig {
        agent: AgentConfig {
            env: Some(Env::from_home(&home)),
            bind_interval: Duration::from_millis(100),
            poll_interval: Duration::from_millis(50),
            ..AgentConfig::default()
        },
        ..SourceConfig::default()
    };
    let jdir = dir.path().join("journal");
    crate::store::ensure_private_dir(&jdir).unwrap();
    let journal = Arc::new(Journal::open(&jdir).unwrap());
    let control: Arc<dyn ControlMethods> = fb.clone();
    let source = Source::new(engine, journal, Some(control), cfg);
    tokio::spawn(source.agent.clone().run());
    Rig { _dir: dir, fb, source, machine }
}

async fn hello(c: &mut Conn) {
    c.ok("session.hello", json!({"protocols": yahui_protocol::version::supported_ranges(), "device_id": "test", "client": {"platform": "test", "version": "0"}})).await;
}

/// The agent terminal's public id and conversation, once the binder bound
/// it (through the backend's process facts and the reported session).
async fn bound(c: &mut Conn, m: &MachineId) -> (String, String) {
    let deadline = tokio::time::Instant::now() + TIMEOUT;
    loop {
        let r = c.ok("catalog.get", json!({"machine_id": m})).await;
        let terms = r["snapshot"]["terminals"].as_array().cloned().unwrap_or_default();
        if let Some(t) = terms.iter().find(|t| t["chat_binding"]["state"] == "bound") {
            return (t["id"].as_str().unwrap().to_owned(), t["chat_binding"]["conversation_id"].as_str().unwrap().to_owned());
        }
        assert!(tokio::time::Instant::now() < deadline, "the agent terminal was not bound: {terms:?}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// What the conversation shows: each item as the snapshot carries it (its
/// revision aside: it counts the reader's changes), its times (`*_at`) as
/// milliseconds after the conversation's first: the recording plays now,
/// so played again later it holds the same gaps at other times.
fn items(snapshot: &Value) -> Vec<String> {
    let mut items: Vec<Value> = snapshot["items"].as_array().unwrap().clone();
    for i in &mut items {
        i.as_object_mut().unwrap().remove("revision");
    }
    relative_times(&mut items);
    items.iter().map(Value::to_string).collect()
}

/// Every `*_at` time in `items` as milliseconds after the earliest one.
fn relative_times(items: &mut [Value]) {
    fn visit(v: &mut Value, f: &mut dyn FnMut(&mut Value)) {
        match v {
            Value::Object(m) => {
                for (k, x) in m.iter_mut() {
                    if k.ends_with("_at") && x.as_str().and_then(yahui_testrun::clock::parse).is_some() {
                        f(x);
                    } else {
                        visit(x, f);
                    }
                }
            }
            Value::Array(a) => a.iter_mut().for_each(|x| visit(x, f)),
            _ => {}
        }
    }
    let at = |v: &Value| v.as_str().and_then(yahui_testrun::clock::parse).unwrap();
    let mut first = i64::MAX;
    items.iter_mut().for_each(|i| visit(i, &mut |t| first = first.min(at(t))));
    items.iter_mut().for_each(|i| visit(i, &mut |t| *t = (at(t) - first).into()));
}

async fn wait_state(c: &mut Conn, what: &str, f: impl Fn(&Value) -> bool) -> Value {
    let deadline = tokio::time::Instant::now() + TIMEOUT;
    let mut s = c.ok("fake.testrun.state", json!({})).await;
    while !f(&s) {
        assert!(tokio::time::Instant::now() < deadline, "{what}: {s}");
        let v = s["version"].as_u64().unwrap();
        s = c.ok("fake.testrun.wait", json!({"after": v, "timeout_ms": 2000})).await;
    }
    s
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_recording_binds_reads_answers_and_seeks_back() {
    let r = rig().await;
    let mut c = Conn::open(&r.source);
    hello(&mut c).await;
    let cat = c.ok("fake.testrun.catalog", json!({})).await;
    assert!(cat["agents"].as_array().unwrap().iter().any(|a| a["agent"] == "claude"), "{cat}");
    let rec = yahui_testrun::bundle::recording("claude").unwrap();
    let ask = rec.index_of("ask").unwrap();
    let next = rec.index_of("ask2").unwrap();

    // Loaded after the question: the player waits, the dialog is on screen.
    let s = c.ok("fake.testrun.load", json!({"recording": "claude", "index": ask + 1})).await;
    assert_eq!((s["loaded"].as_bool(), s["index"].as_u64(), s["at"].as_str()), (Some(true), Some(ask as u64 + 1), Some("ask")), "{s}");
    assert_eq!(s["waiting"], true);
    assert_eq!(s["timeline"].as_array().unwrap().len(), rec.timeline.len());

    // Bound through the real binder: the placeholder process and the
    // reported session file.
    let (term, conv) = bound(&mut c, &r.machine).await;
    let w = c.ok("agent.watch", json!({"machine_id": r.machine, "conversation_id": conv})).await;
    let first = items(&w["snapshot"]);
    let shown = first.join("\n");
    assert!(shown.contains("Add a --verbose flag to the demo CLI"), "{shown}");
    assert!(shown.contains("Which form should the flag take?"), "{shown}");
    let generation = w["snapshot"]["conversation"]["generation"].clone();

    // The screen the adapter reads is the recording's dialog; its keys
    // (the arrows `answer_steps` asks for, then Enter) go to the player.
    let def = yahui_agents::agents::find("claude").unwrap();
    let screen = r.fb.terminal_screen(SESSION, AGENT_TERM).await.unwrap();
    let read = if screen.ansi { Screen::from_ansi(&screen.text) } else { Screen::from_text(&screen.text) };
    let st = (def.screen.unwrap())(&read);
    let dialog = st.dialog().cloned().unwrap_or_else(|| panic!("no dialog on screen: {st:?}"));
    for step in answer_steps(&dialog, 0) {
        let keys: Vec<&'static str> = match step {
            AnswerStep::MoveTo(i) => arrows_for(&dialog, dialog.selected.unwrap(), i),
            AnswerStep::Choose | AnswerStep::Submit => vec!["enter"],
            AnswerStep::MoveToSubmit => panic!("not a form"),
        };
        for k in keys {
            r.fb.agent_input(SESSION, AGENT_TERM, AgentInput::Key { key: k }).await.unwrap();
        }
    }
    // The recording plays on to the follow-up question.
    c.ok("fake.testrun.speed", json!({"value": 16})).await;
    let s = wait_state(&mut c, "at the follow-up question", |s| s["at"] == "ask2" && s["waiting"] == true).await;
    assert_eq!(s["index"].as_u64(), Some(next as u64 + 1), "{s}");
    assert!(s["log"].as_array().unwrap().iter().any(|l| l["input"] == "key enter"), "{s}");
    let world = r.fb.world();
    assert!(world.input_log.iter().any(|e| e.terminal == AGENT_TERM && e.key == "enter"));
    // The answer reached the conversation.
    let deadline = tokio::time::Instant::now() + TIMEOUT;
    loop {
        let e = c.event("agent.patch").await;
        if e["params"]["data"].to_string().contains("User has answered your questions") {
            break;
        }
        assert!(tokio::time::Instant::now() < deadline);
    }

    // Seeking back rebuilds the files: a new generation, and watched
    // again the same items as before.
    c.ok("fake.testrun.seek", json!({"index": ask + 1})).await;
    let reset = c.event("agent.reset").await;
    assert_eq!(reset["params"]["data"]["conversation_id"], conv.as_str(), "{reset}");
    let again = loop {
        let w = c.ok("agent.watch", json!({"machine_id": r.machine, "conversation_id": conv})).await;
        if w["snapshot"]["conversation"]["generation"] != generation {
            break w;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    assert_eq!(items(&again["snapshot"]), first);
    let s = c.ok("fake.testrun.state", json!({})).await;
    assert_eq!((s["at"].as_str(), s["waiting"].as_bool()), (Some("ask"), Some(true)), "{s}");
    // Still the same binding (the same placeholder process).
    assert_eq!(bound(&mut c, &r.machine).await, (term, conv));

    // The mirror terminal shows the agent's frame.
    let mirror = r.fb.views.screen_of(SESSION, MIRROR_TERM);
    assert!(String::from_utf8_lossy(&mirror).contains("Which form should the flag take?"));

    // Loading another start kills the placeholder; shutting down too.
    let pid = r.fb.world().sessions[SESSION].terminals[0].pid.unwrap();
    c.ok("fake.testrun.load", json!({"recording": "claude", "index": 0})).await;
    let pid2 = r.fb.world().sessions[SESSION].terminals[0].pid.unwrap();
    assert_ne!(pid, pid2);
    assert!(!yahui_agents::binding::inspect(pid).is_some(), "the old placeholder still runs");
    r.fb.testrun().unwrap().shutdown();
    assert!(!yahui_agents::binding::inspect(pid2).is_some(), "the placeholder outlived the shutdown");
}

/// The window's Step Back (`back`) and a branch taken from its timeline
/// (`take {index, rule}`); the state carries each point's branches, the
/// branch the player is on and where Step Back goes.
#[tokio::test]
async fn the_window_steps_back_and_takes_a_branch() {
    let dir = tempfile::tempdir().unwrap();
    let home = std::fs::canonicalize(dir.path()).unwrap().join("home");
    FsSink::prepare(&home).unwrap();
    let fb = FakeBackend::open_testrun(&home).unwrap();
    let ctl = |m: &str, p: Value| fb.control(&format!("fake.testrun.{m}"), &p).unwrap();
    let rec = yahui_testrun::bundle::recording("claude").unwrap();
    let ask = rec.index_of("ask").unwrap();
    let paste = rec.index_of("paste-image").unwrap();

    let s = ctl("load", json!({"recording": "claude", "index": ask + 2})).unwrap();
    // Each point's rules that play off-path nodes.
    assert_eq!(
        s["timeline"][ask]["branches"],
        json!([{"rule": 1, "note": "the long form only", "match": "answer 2", "takes": true},
               {"rule": 2, "note": "cancel: the turn stops", "match": "key esc", "takes": true}])
    );
    assert_eq!(s["timeline"][paste]["branches"][1], json!({"rule": 2, "note": "another message with the image", "match": "any prompt", "takes": false}));
    assert_eq!(s["timeline"][0]["branches"], json!([]));
    assert_eq!((s["back_to"].as_u64(), s["fork"].is_null()), (Some(ask as u64 + 1), true), "{s}");

    // Step Back: the question again.
    let s = ctl("back", json!({})).unwrap();
    assert_eq!((s["index"].as_u64(), s["at"].as_str(), s["waiting"].as_bool()), (Some(ask as u64 + 1), Some("ask"), Some(true)), "{s}");

    // A branch taken: after its point, the rule fired as the answer would; the
    // player is on it until Step Back.
    ctl("speed", json!({"value": 0.25})).unwrap();
    let r = ctl("take", json!({"index": ask, "rule": 1})).unwrap();
    assert_eq!(r["reaction"]["reaction"], "rule", "{r}");
    let s = &r["state"];
    assert_eq!((s["index"].as_u64(), s["fork"].clone(), s["back_to"].as_u64(), s["playing"].as_bool()),
               (Some(ask as u64 + 1), json!({"point": ask, "rule": 1}), Some(ask as u64 + 1), Some(true)), "{s}");
    let s = ctl("back", json!({})).unwrap();
    assert_eq!((s["index"].as_u64(), s["at"].as_str(), s["fork"].is_null(), s["playing"].as_bool()), (Some(ask as u64 + 1), Some("ask"), true, Some(false)), "{s}");
    assert_eq!(s["branch"], json!([]));

    // Not taken: a rule that wants the user's message, a rule or point that does not exist.
    assert!(ctl("take", json!({"index": paste, "rule": 2})).is_err());
    assert!(ctl("take", json!({"index": ask, "rule": 9})).is_err());
    assert!(ctl("take", json!({"index": rec.timeline.len(), "rule": 0})).is_err());
    assert!(ctl("take", json!({"index": ask})).is_err());

    // At the start Step Back does nothing.
    ctl("seek", json!({"index": 0})).unwrap();
    let s = ctl("back", json!({})).unwrap();
    assert_eq!((s["index"].as_u64(), s["back_to"].is_null()), (Some(0), true), "{s}");
    fb.testrun().unwrap().shutdown();
}

#[tokio::test]
async fn a_testrun_home_needs_its_marker() {
    let dir = tempfile::tempdir().unwrap();
    assert!(FakeBackend::open_testrun(dir.path()).is_err());
    FsSink::prepare(dir.path()).unwrap();
    let fb = FakeBackend::open_testrun(dir.path()).unwrap();
    let s = fb.control("fake.testrun.state", &json!({})).unwrap().unwrap();
    assert_eq!(s["loaded"], false);
    assert!(fb.control("fake.testrun.play", &json!({})).unwrap().is_err());
    assert!(fb.control("fake.testrun.load", &json!({"recording": "no-such"})).unwrap().is_err());
    // A plain fake backend has no Test Run.
    let plain = FakeBackend::open(None).unwrap();
    assert!(plain.control("fake.testrun.state", &json!({})).unwrap().is_err());
}

/// `request.answer` for the request (`AgentIntent::to_submit`, as the
/// client sends it); the command's final record.
async fn answer_request(c: &mut Conn, m: &MachineId, term: &str, conv: &str, token: &str, n: u32, ans: yahui_protocol::agent::RequestAnswer) -> Value {
    use yahui_protocol::agent::{AgentIntent, AgentTarget};
    let target = AgentTarget { conversation_id: conv.into(), binding_token: token.into(), runtime_epoch: None };
    let id = format!("cmd_{n:032x}");
    let params = AgentIntent::Answer(ans).to_submit(m.clone(), yahui_protocol::CommandId::from(id.clone()), term.into(), &target);
    let mut rec = c.ok("command.submit", serde_json::to_value(params).unwrap()).await;
    let deadline = tokio::time::Instant::now() + TIMEOUT;
    while matches!(rec["state"].as_str(), Some("accepted" | "dispatching")) {
        assert!(tokio::time::Instant::now() < deadline, "the answer did not end: {rec}");
        tokio::time::sleep(Duration::from_millis(100)).await;
        rec = c.ok("command.get", json!({"machine_id": m, "command_id": id})).await;
    }
    rec
}

/// The pending request of a watched conversation once the screen shows one
/// that `f` accepts (the record can be read after the screen: a dialog is
/// checked against it again at the next read), and the binding token.
async fn pending_request(c: &mut Conn, m: &MachineId, conv: &str, f: impl Fn(&Value) -> bool) -> (Value, String) {
    let deadline = tokio::time::Instant::now() + TIMEOUT;
    loop {
        let w = c.ok("agent.watch", json!({"machine_id": m, "conversation_id": conv})).await;
        let token = w["snapshot"]["conversation"]["binding"].as_str().unwrap_or_default().to_owned();
        if let Some(q) = w["snapshot"]["live"]["requests"].as_array().and_then(|a| a.first()).filter(|q| f(q)) {
            return (q.clone(), token);
        }
        assert!(tokio::time::Instant::now() < deadline, "no request: {w}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Two questions on tabs (Claude Code) answered in one action through the
/// source: one request with both questions (`answer_by: questions`), one
/// `request.answer` with an answer per question; the adapter walks the
/// tabs with keys, each screen read first, and the recording plays the
/// recorded answers. Off the recording's path (no branch for the first
/// tab's other option) the first tab does not move on: the walk stops,
/// nothing is sent.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_questions_on_tabs_are_answered_in_one_action() {
    use yahui_protocol::agent::{AnswerItem, RequestAnswer};
    let rec = yahui_testrun::bundle::recording("claude").unwrap();
    let ask2 = rec.index_of("ask2").unwrap();
    let answers = |req: &Value, picks: &[usize]| -> RequestAnswer {
        let qs = req["questions"].as_array().unwrap();
        RequestAnswer {
            request_id: req["id"].as_str().unwrap().into(),
            option_id: "submit".into(),
            text: None,
            answers: qs
                .iter()
                .zip(picks)
                .map(|(q, &o)| AnswerItem { question_id: q["id"].as_str().unwrap().into(), option_ids: vec![q["options"][o]["id"].as_str().unwrap().into()], text: None })
                .collect(),
        }
    };

    for (n, picks, sent) in [(1u32, [0usize, 1usize], true), (2, [1, 0], false)] {
        let r = rig().await;
        let mut c = Conn::open(&r.source);
        hello(&mut c).await;
        c.ok("fake.testrun.load", json!({"recording": "claude", "index": ask2 + 1})).await;
        c.ok("fake.testrun.speed", json!({"value": 16})).await;
        let (term, conv) = bound(&mut c, &r.machine).await;
        let (req, token) = pending_request(&mut c, &r.machine, &conv, |q| q["answer_by"] == "questions").await;
        assert_eq!((req["answer_by"].as_str(), req["unavailable"].as_str()), (Some("questions"), None), "{req}");
        // The form's "Chat about this" beside the submit option; its write-in
        // rows take typed text (the Test Run terminal pastes).
        assert_eq!(
            req["options"],
            json!([{"id": "submit", "label": "Submit", "kind": "submit"}, {"id": "o4", "label": "Chat about this", "kind": "decline"}]),
            "{req}"
        );
        assert_eq!(req["types_text"], json!(true), "{req}");
        let headers: Vec<&str> = req["questions"].as_array().unwrap().iter().map(|q| q["header"].as_str().unwrap()).collect();
        assert_eq!(headers, ["Output", "Levels"]);

        let out = answer_request(&mut c, &r.machine, &term, &conv, &token, n, answers(&req, &picks)).await;
        let s = c.ok("fake.testrun.state", json!({})).await;
        if sent {
            assert!(out.to_string().contains("\"outcome\":\"sent\""), "{out}");
            let s = wait_state(&mut c, "the recorded answers played", |s| s["at"] == "edit" && s["waiting"] == true).await;
            let keys: Vec<&str> = s["log"].as_array().unwrap().iter().filter_map(|l| l["input"].as_str()).collect();
            assert_eq!(keys, ["key enter", "key down", "key enter", "key enter"], "{s}");
        } else {
            assert!(out.to_string().contains("answer_in_terminal"), "{out}");
            assert_eq!((s["at"].as_str(), s["waiting"].as_bool()), (Some("ask2"), Some(true)), "{s}");
            // The request is the first tab's again, with another option
            // selected: the same request, nothing sent.
            let (now, _) = pending_request(&mut c, &r.machine, &conv, |_| true).await;
            assert_eq!((&now["id"], &now["answer_by"]), (&req["id"], &req["answer_by"]), "{now}");
        }
        r.fb.testrun().unwrap().shutdown();
    }
}

/// A question that takes several choices, answered in one action (Test
/// Run's `ms`): Space on each option chosen, Enter on "Submit", Enter on
/// "Submit answers".
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn several_choices_are_answered_in_one_action() {
    use yahui_protocol::agent::{AnswerItem, RequestAnswer};
    let rec = yahui_testrun::bundle::recording("claude").unwrap();
    let ms = rec.index_of("ms").unwrap();
    let r = rig().await;
    let mut c = Conn::open(&r.source);
    hello(&mut c).await;
    c.ok("fake.testrun.load", json!({"recording": "claude", "index": ms + 1})).await;
    c.ok("fake.testrun.speed", json!({"value": 16})).await;
    let (term, conv) = bound(&mut c, &r.machine).await;
    let (req, token) = pending_request(&mut c, &r.machine, &conv, |q| q["answer_by"] == "questions").await;
    let q = &req["questions"][0];
    assert_eq!((q["multi_select"].as_bool(), req["types_text"].as_bool()), (Some(true), Some(true)), "{req}");
    let id = |j: usize| q["options"][j]["id"].as_str().unwrap().into();
    let ans = RequestAnswer {
        request_id: req["id"].as_str().unwrap().into(),
        option_id: "submit".into(),
        text: None,
        answers: vec![AnswerItem { question_id: q["id"].as_str().unwrap().into(), option_ids: vec![id(0), id(2)], text: None }],
    };
    let out = answer_request(&mut c, &r.machine, &term, &conv, &token, 1, ans).await;
    assert!(out.to_string().contains("\"outcome\":\"sent\""), "{out}");
    let s = wait_state(&mut c, "the answers played", |s| s["at"] == "wakeup-fire" && s["waiting"] == true).await;
    let keys: Vec<&str> = s["log"].as_array().unwrap().iter().filter_map(|l| l["input"].as_str()).collect();
    assert_eq!(keys, ["key space", "key down", "key down", "key space", "key down", "key down", "key enter", "key enter"], "{s}");
    r.fb.testrun().unwrap().shutdown();
}
