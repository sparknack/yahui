//! Test Run end to end: `yahui-gateway testrun hub` (a hub on its own
//! socket, its fake source playing a recording into a test home), the
//! client library on that socket as the app connects, `testrun ctl` as the
//! app drives the player.
//!
//! Real: the gateway commands, hub, source, binder (the placeholder
//! process and the reported session file), Claude's reader and screen
//! reader, the request built from the screen, the answer's keys, the
//! player reacting to them, the reset after seeking back. Played: the
//! agent (the `claude` recording).

mod common;

use common::*;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::time::Duration;
use yahui_client::{AgentWatch, AgentWatchEvent, Invite};
use yahui_protocol::agent::{AnswerBy, AnswerItem, ChatBinding, ConversationState, Receipt, RequestKind, REQUEST_ANSWER};
use yahui_protocol::MachineId;

struct TestRunHub {
    tmp: tempfile::TempDir,
    root: PathBuf,
    child: Option<Child>,
    stdin: Option<ChildStdin>,
    ready: Value,
}

impl TestRunHub {
    fn start() -> TestRunHub {
        // Short: the sockets live in it.
        let tmp = tempfile::Builder::new().prefix("ytr-").tempdir_in("/tmp").unwrap();
        let root = tmp.path().join("t");
        let log = std::fs::File::create(tmp.path().join("hub.log")).unwrap();
        let mut child = Command::new(gateway())
            .args(["testrun", "hub", "--home"])
            .arg(&root)
            .args(["--log-level", "debug"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(log)
            .spawn()
            .unwrap();
        let stdin = child.stdin.take();
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).unwrap();
        let ready: Value = serde_json::from_str(&line).unwrap_or_else(|e| panic!("{e}: {line:?}"));
        let h = TestRunHub { tmp, root, child: Some(child), stdin, ready };
        assert_eq!(h.ready["event"], "ready", "{}", h.ready);
        h
    }

    fn home(&self) -> PathBuf {
        std::fs::canonicalize(&self.root).unwrap()
    }

    fn invite(&self) -> Invite {
        Invite::local(self.ready["gateway_id"].as_str().unwrap(), Path::new(self.ready["socket"].as_str().unwrap()))
    }

    /// `testrun ctl METHOD PARAMS`: the result, or `Err({"error": …})`.
    fn ctl(&self, method: &str, params: Value) -> Result<Value, Value> {
        let out = Command::new(gateway())
            .args(["testrun", "ctl", "--home"])
            .arg(&self.root)
            .args([method, &params.to_string()])
            .output()
            .unwrap();
        let v: Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{method}: {e}: {}", String::from_utf8_lossy(&out.stdout)));
        assert_eq!(out.status.success(), v.get("error").is_none(), "{method}: {v}");
        if out.status.success() {
            Ok(v)
        } else {
            Err(v)
        }
    }

    fn ok(&self, method: &str, params: Value) -> Value {
        self.ctl(method, params).unwrap_or_else(|e| panic!("{method}: {e}"))
    }

    /// Long-polls the player until `f` holds.
    fn until(&self, what: &str, f: impl Fn(&Value) -> bool) -> Value {
        let deadline = std::time::Instant::now() + TIMEOUT;
        let mut s = self.ok("state", json!({}));
        while !f(&s) {
            assert!(std::time::Instant::now() < deadline, "{what}: {s}");
            s = self.ok("wait", json!({"after": s["version"], "timeout_ms": 2000}));
        }
        s
    }

    /// Closes stdin (the app quits): the hub ends and stops its source.
    fn stop(&mut self) -> std::process::ExitStatus {
        drop(self.stdin.take());
        let mut c = self.child.take().unwrap();
        wait_sync("the Test Run hub exits", || c.try_wait().unwrap())
    }
}

impl Drop for TestRunHub {
    fn drop(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        let lock = self.root.join("source/lock");
        if let Some(pid) = std::fs::read_to_string(&lock).ok().and_then(|s| s.trim().parse::<i32>().ok()) {
            if alive(pid) {
                // SAFETY: a signal to this test's source.
                unsafe { libc::kill(pid, libc::SIGKILL) };
            }
        }
        if std::thread::panicking() {
            for l in [self.tmp.path().join("hub.log"), self.root.join("source/source.log")] {
                let text = std::fs::read_to_string(&l).unwrap_or_default();
                let tail: Vec<&str> = text.lines().rev().take(80).collect();
                eprintln!("===== {} (tail) =====", l.display());
                for line in tail.into_iter().rev() {
                    eprintln!("{line}");
                }
            }
        }
    }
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
            Err(_) => panic!("{what}: timed out; live {:?}", w.state().and_then(|s| s.live().cloned())),
        }
    }
}

/// The conversation's items as the client holds them (revisions aside),
/// their times (`*_at`) as milliseconds after the conversation's first: the
/// recording plays now, so played again later it holds the same gaps at
/// other times.
fn items(s: &ConversationState) -> Vec<String> {
    let mut items: Vec<Value> = s.items().iter().map(|i| serde_json::to_value(i).unwrap()).collect();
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

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_recorded_question_is_answered_through_the_hub() {
    let mut h = TestRunHub::start();
    let m = MachineId::from(h.ready["machine_id"].as_str().unwrap());
    assert_eq!(h.ready["socket"].as_str(), Some(h.home().join("run/hub.sock").to_str().unwrap()));
    assert!(h.home().join("home/.yahui-testrun").is_file());
    let c = client(vec![h.invite()]);
    wait_machines(&c, &[m.to_string()]).await;

    // The catalog names the claude recording and its points.
    let cat = h.ok("catalog", json!({}));
    let claude = cat["agents"].as_array().unwrap().iter().find(|a| a["agent"] == "claude").expect("claude in the catalog");
    let rec = claude["recordings"].as_array().unwrap().iter().find(|r| r["id"] == "claude").expect("the claude recording");
    let ask = rec["timeline"].as_array().unwrap().iter().position(|p| p["id"] == "ask").unwrap();

    // Loaded after the question: the dialog is on screen, the player waits.
    assert!(h.ctl("play", json!({})).is_err(), "nothing loaded yet");
    let s = h.ok("load", json!({"recording": "claude", "index": ask + 1}));
    assert_eq!((s["at"].as_str(), s["waiting"].as_bool()), (Some("ask"), Some(true)), "{s}");
    let pid = s["pid"].as_u64().unwrap() as i32;
    assert!(alive(pid));

    // Bound, through the hub: the conversation and the question request.
    let v = wait_catalog(&c, m.as_str(), "bound", |v| v.state.terminals().any(|t| matches!(t.chat_binding, ChatBinding::Bound { .. }))).await;
    let t = v.state.terminals().find(|t| matches!(t.chat_binding, ChatBinding::Bound { .. })).unwrap().clone();
    assert_eq!(t.agent.as_ref().map(|a| a.kind.as_str()), Some("claude"));
    let ChatBinding::Bound { conversation_id, .. } = t.chat_binding.clone() else { unreachable!() };
    let cw = c.watch_agent(&m, &conversation_id, None);
    // The question form is answered together with the record's question
    // (`answer_by: questions`); the record can be read after the screen,
    // so the request is taken once it says so.
    let answerable = |s: &ConversationState| s.live().and_then(|l| l.requests.first()).is_some_and(|r| r.answer_by == Some(AnswerBy::Questions));
    let s = until(&cw, "the question", answerable).await;
    let before = items(&s);
    let generation = s.conversation().generation.clone();
    assert!(before.iter().any(|i| i.contains("Add a --verbose flag to the demo CLI")), "{before:?}");
    let req = s.live().unwrap().requests[0].clone();
    assert_eq!((req.kind.clone(), req.unavailable.clone()), (RequestKind::Question, None), "{req:?}");
    assert!(req.options.iter().any(|o| o.id.as_str() == "submit"), "{req:?}");
    let q = &req.questions[0];
    assert_eq!(req.questions.len(), 1, "{req:?}");
    let option = q.options.iter().find(|o| o.label == "-v and --verbose").expect("the recorded option").id.clone();
    until(&cw, "answerable", |s| s.capabilities().allows(REQUEST_ANSWER)).await;

    // Answered with the recorded option: the adapter types the keys, the
    // player takes them and plays on to the follow-up question.
    h.ok("speed", json!({"value": 16}));
    let answer = AnswerItem { question_id: q.id.clone(), option_ids: vec![option], text: None };
    let sent = cw.answer(req.id.as_str(), "submit", None, vec![answer], TIMEOUT).await.unwrap();
    let deadline = tokio::time::Instant::now() + TIMEOUT;
    let rec = loop {
        let rec = cw.check(&sent.command_id).await.unwrap();
        if Receipt::of(&rec) != Receipt::Pending || tokio::time::Instant::now() > deadline {
            break rec;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    assert_eq!(Receipt::of(&rec), Receipt::Delivered, "{rec:?}");
    let s = h.until("at the follow-up question", |s| s["at"] == "ask2" && s["waiting"] == true);
    assert!(s["log"].as_array().unwrap().iter().any(|l| l["input"] == "key enter" && l["at"] == "ask"), "{s}");
    let after = until(&cw, "the answer and the follow-up", |s| items(s).iter().any(|i| i.contains("toolu_ask2"))).await;
    assert!(items(&after).iter().any(|i| i.contains("toolu_ask") && i.contains(r#""answers":["-v and --verbose"]"#)), "{:?}", items(&after));

    // Seeking back: a new generation, the same conversation as before.
    let s = h.ok("seek", json!({"index": ask + 1}));
    assert_eq!((s["at"].as_str(), s["waiting"].as_bool()), (Some("ask"), Some(true)), "{s}");
    let again = until(&cw, "a new generation", |s| s.conversation().generation != generation && !items(s).is_empty()).await;
    assert_eq!(items(&again), before);

    // The app quits: the hub ends, its source stops, and the placeholder with it.
    assert!(h.stop().success());
    wait_sync("the placeholder ends", || (!alive(pid)).then_some(()));
    let lock = h.root.join("source/lock");
    let holder = std::fs::read_to_string(&lock).ok().and_then(|s| s.trim().parse::<i32>().ok());
    if let Some(p) = holder {
        wait_sync("the source ends", || (!alive(p)).then_some(()));
    }
    c.shutdown();
}
