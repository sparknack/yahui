//! Drives `yahui term …` as a script would, against fake sources behind a
//! real hub (harness of the yahui-hub tests).

#[path = "../../yahui-hub/tests/common/mod.rs"]
mod common;

use common::*;
use serde_json::{json, Value};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const YAHUI: &str = env!("CARGO_BIN_EXE_yahui");

fn yahui(hubs: &Path, args: &[&str]) -> Output {
    Command::new(YAHUI)
        .arg("--hubs")
        .arg(hubs)
        .args(args)
        .output()
        .unwrap()
}

fn yahui_stdin(hubs: &Path, args: &[&str], input: &str) -> Output {
    let mut child = Command::new(YAHUI)
        .arg("--hubs")
        .arg(hubs)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

/// Every JSON line of stdout.
fn lines(o: &Output) -> Vec<Value> {
    String::from_utf8_lossy(&o.stdout)
        .lines()
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{e}: {l}")))
        .collect()
}

/// The last JSON line, asserting success.
fn ok(o: Output) -> (Value, Vec<Value>) {
    let all = lines(&o);
    assert!(
        o.status.success(),
        "yahui failed ({}): {}\n{all:?}",
        o.status,
        String::from_utf8_lossy(&o.stderr)
    );
    let last = all.last().expect("a JSON line").clone();
    assert_eq!(last["ok"], true, "{last}");
    (last, all)
}

fn screen_text(v: &Value) -> String {
    v["screens"]
        .as_object()
        .unwrap()
        .values()
        .map(|s| s["text"].as_str().unwrap().to_owned())
        .collect::<Vec<_>>()
        .join("\n")
}

struct Setup {
    _w: World,
    a: Src,
    _ha: HubProc,
    hubs: PathBuf,
    read: PathBuf,
}

fn setup() -> Setup {
    let w = World::new();
    let a = w.source("A").start();
    let ha = w.hub("HA", &a, &[]).start();
    let hubs = w.root().join("invites.json");
    std::fs::write(
        &hubs,
        serde_json::to_string(&vec![ha.device("cli", "control")]).unwrap(),
    )
    .unwrap();
    let read = w.root().join("read.json");
    std::fs::write(
        &read,
        serde_json::to_string(&vec![ha.device("ro", "read")]).unwrap(),
    )
    .unwrap();
    Setup {
        _w: w,
        a,
        _ha: ha,
        hubs,
        read,
    }
}

#[test]
fn screen_and_run_in_both_modes() {
    let s = setup();
    // Rendered: something already on the terminal.
    s.a.call(
        "fake.output",
        json!({"session": "lite", "terminal_id": "term-1", "text": "hello-cli\r\n"}),
    );
    let (v, _) = ok(yahui(
        &s.hubs,
        &[
            "term",
            "screen",
            "A",
            "--tab",
            "1",
            "--session",
            "lite",
            "--wait-text",
            "hello-cli",
        ],
    ));
    assert_eq!(v["mode"], "rendered");
    assert_eq!(v["members"].as_array().unwrap().len(), 1);
    let tid = v["members"][0]["terminal_id"].as_str().unwrap().to_owned();
    let scr = &v["screens"][&tid];
    assert!(scr["text"].as_str().unwrap().contains("hello-cli"), "{v}");
    assert_eq!(scr["cols"], 80);
    assert_eq!(scr["rows"], 24);
    assert_eq!(scr["cursor"]["y"], 1);
    wait_fake_views(&s.a, 0);

    // The same terminal by id, rendered input.
    let (v, _) = ok(yahui(
        &s.hubs,
        &[
            "term",
            "run",
            "A",
            "--terminal",
            &tid,
            "--type",
            "typed-rendered",
            "--key",
            "enter",
            "--wait-text",
            "typed-rendered",
        ],
    ));
    assert!(screen_text(&v).contains("typed-rendered"), "{v}");

    // Stream: a two-terminal tab, input into the second member.
    let (v, _) = ok(yahui(
        &s.hubs,
        &[
            "term", "screen", "A", "--tab", "edit", "--cols", "61", "--rows", "20",
        ],
    ));
    assert_eq!(v["mode"], "stream");
    let members = v["members"].as_array().unwrap().clone();
    assert_eq!(members.len(), 2);
    assert_eq!(members[0]["cols"], 30);
    let second = members[1]["terminal_id"].as_str().unwrap().to_owned();
    let (v, _) = ok(yahui(
        &s.hubs,
        &[
            "term",
            "run",
            "A",
            "--tab",
            "edit",
            "--into",
            &second,
            "--type",
            "echo stream-cli",
            "--key",
            "enter",
            "--wait-text",
            "echo stream-cli",
        ],
    ));
    assert!(v["screens"][&second]["text"]
        .as_str()
        .unwrap()
        .contains("echo stream-cli"));
    wait_fake_views(&s.a, 0);

    // A read-only device is refused with a JSON error.
    let o = yahui(&s.read, &["term", "screen", "A", "--tab", "run"]);
    assert_eq!(o.status.code(), Some(1));
    let last = lines(&o).pop().unwrap();
    assert_eq!(last["ok"], false);
    assert_eq!(last["error"]["code"], "forbidden", "{last}");
    // An unknown tab.
    let o = yahui(
        &s.hubs,
        &["--timeout", "1", "term", "screen", "A", "--tab", "nope"],
    );
    assert_eq!(o.status.code(), Some(1));
    assert_eq!(lines(&o).pop().unwrap()["error"]["code"], "not_found");
}

#[test]
fn scripts_run_several_steps_over_one_view() {
    let s = setup();
    let script = s._w.root().join("steps.txt");
    std::fs::write(
        &script,
        "# several steps over one stream view\n\
         wait-size 60 20\n\
         type first line\n\
         key enter\n\
         wait-text first line\n\
         paste pasted\\n\n\
         wait-text pasted\n\
         expect-absent never-typed\n\
         sleep-ms 50\n\
         expect-absent never-typed\n\
         screen\n\
         type second\\n\n\
         wait-text second\n",
    )
    .unwrap();
    let (v, all) = ok(yahui(
        &s.hubs,
        &[
            "term",
            "script",
            "A",
            "--tab",
            "run",
            "--cols",
            "60",
            "--rows",
            "20",
            script.to_str().unwrap(),
        ],
    ));
    assert_eq!(v["steps"], 12);
    assert_eq!(all.len(), 2, "one `screen` line and the result: {all:?}");
    assert!(screen_text(&all[0]["screen"].clone().pipe_screens()).contains("pasted"));
    // `screen` lines carry the members with their sizes.
    assert_eq!(all[0]["members"][0]["cols"], 60, "{}", all[0]);
    assert_eq!(all[0]["members"][0]["rows"], 20, "{}", all[0]);
    let text = screen_text(&v);
    let first = text.find("first line").unwrap();
    let pasted = text.find("pasted").unwrap();
    let second = text.find("second").unwrap();
    assert!(first < pasted && pasted < second, "{text}");
    wait_fake_views(&s.a, 0);

    // Rendered, from stdin; a failing wait names its line and keeps the screen.
    let o = yahui_stdin(
        &s.hubs,
        &[
            "--timeout",
            "2",
            "term",
            "script",
            "A",
            "--tab",
            "1",
            "--session",
            "lite",
            "-",
        ],
        "type from-stdin\nkey enter\nwait-text from-stdin\nwait-text never-there\n",
    );
    assert_eq!(
        o.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    let last = lines(&o).pop().unwrap();
    assert_eq!(last["ok"], false);
    assert_eq!(last["error"]["code"], "timeout", "{last}");
    assert_eq!(last["line"], 4);
    assert!(screen_text(&last).contains("from-stdin"));
    wait_fake_views(&s.a, 0);

    // A script that does not parse is refused before any input.
    let o = yahui_stdin(
        &s.hubs,
        &["term", "script", "A", "--tab", "run", "-"],
        "type ok\nfly away\n",
    );
    assert_eq!(o.status.code(), Some(1));
    let last = lines(&o).pop().unwrap();
    assert_eq!(last["error"]["code"], "usage");
    assert!(!screen_text(&last).contains("ok"), "{last}");
}

trait PipeScreens {
    fn pipe_screens(self) -> Value;
}

impl PipeScreens for Value {
    /// `{"screen": {...}}` lines hold the screens map directly.
    fn pipe_screens(self) -> Value {
        json!({ "screens": self })
    }
}

/// A running `yahui term watch` whose JSON lines are collected by a thread.
struct Watcher {
    child: std::process::Child,
    rx: std::sync::mpsc::Receiver<Value>,
    seen: Vec<Value>,
}

impl Watcher {
    fn start(hubs: &Path, args: &[&str]) -> Watcher {
        let mut child = Command::new(YAHUI)
            .arg("--hubs")
            .arg(hubs)
            .args(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let out = child.stdout.take().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            use std::io::BufRead;
            for l in std::io::BufReader::new(out).lines() {
                let Ok(l) = l else { break };
                let v: Value = serde_json::from_str(&l).unwrap_or_else(|e| panic!("{e}: {l}"));
                if tx.send(v).is_err() {
                    break;
                }
            }
        });
        Watcher {
            child,
            rx,
            seen: Vec::new(),
        }
    }

    /// The first line (from the start) that satisfies `f`.
    fn line(&mut self, what: &str, f: impl Fn(&Value) -> bool) -> Value {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
        loop {
            if let Some(l) = self.seen.iter().find(|l| f(l)) {
                return l.clone();
            }
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            match self.rx.recv_timeout(left) {
                Ok(v) => self.seen.push(v),
                Err(_) => panic!("no line for {what}; seen {:?}", self.seen),
            }
        }
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn watch_prints_events_as_json_lines() {
    let s = setup();
    let mut w = Watcher::start(
        &s.hubs,
        &[
            "--timeout",
            "0",
            "term",
            "watch",
            "A",
            "--tab",
            "edit",
            "--screens-ms",
            "50",
            "--frames",
        ],
    );
    let opened = w.line("opened", |l| l["type"] == "opened");
    assert_eq!(opened["mode"], "stream");
    assert_eq!(opened["members"].as_array().unwrap().len(), 2, "{opened}");
    assert!(opened["at_ms"].is_u64() && opened.get("screens").is_none());
    let first = opened["members"][0]["terminal_id"]
        .as_str()
        .unwrap()
        .to_owned();

    // Output reaches a `screens` line.
    s.a.call(
        "fake.output",
        json!({"session": "main", "terminal_id": "term-1", "text": "watched-output\r\n"}),
    );
    let l = w.line("screens with the output", |l| {
        l["type"] == "screens"
            && l["screens"][&first]["text"]
                .as_str()
                .is_some_and(|t| t.contains("watched-output"))
    });
    assert!(l["at_ms"].as_u64().unwrap() >= opened["at_ms"].as_u64().unwrap());
    // --frames: the output events themselves.
    let f = w.line("an output frame", |l| {
        l["type"] == "output" && l["frame"]["terminal_id"] == first.as_str()
    });
    assert!(f["frame"]["data"].is_string(), "{f}");

    // A split adds a member.
    s.a.call(
        "fake.apply",
        json!({"session": "main", "kind": "pane.split",
               "input": {"pane_id": "pane-1", "direction": "down", "terminal": {}}}),
    );
    let m = w.line("three members", |l| {
        l["type"] == "members" && l["members"].as_array().is_some_and(|a| a.len() == 3)
    });
    assert!(m["tab_id"].is_string(), "{m}");

    // A reset and a reconnect are reported in order.
    let id = fake_views(&s.a)[0]["view_id"].as_str().unwrap().to_owned();
    s.a.call("fake.view_reset", json!({"view_id": id, "hold": true}));
    w.line("disconnected", |l| {
        l["type"] == "state" && l["connected"] == false
    });
    w.line("reset", |l| l["type"] == "reset");
    s.a.call("fake.view_reconnect", json!({"view_id": id}));
    w.line("connected", |l| {
        l["type"] == "state" && l["connected"] == true
    });

    // Ended by the other side: a `closed` line and exit status 1.
    s.a.call(
        "fake.view_close",
        json!({"view_id": id, "code": "target_gone"}),
    );
    let c = w.line("closed", |l| l["type"] == "closed");
    assert_eq!(c["code"], "target_gone", "{c}");
    let st = w.child.wait().unwrap();
    assert_eq!(st.code(), Some(1));
    wait_fake_views(&s.a, 0);

    // A bounded watch ends with `end` and exit status 0, closing its view.
    let o = yahui(
        &s.hubs,
        &["--timeout", "1", "term", "watch", "A", "--tab", "run"],
    );
    assert_eq!(o.status.code(), Some(0));
    let all = lines(&o);
    assert_eq!(all.first().unwrap()["type"], "opened");
    assert_eq!(all.last().unwrap()["type"], "end", "{all:?}");
    wait_fake_views(&s.a, 0);
}

#[test]
fn watch_prints_recovered_when_the_view_reopens_itself() {
    let s = setup();
    // A tiny client-side bound: one burst of output overflows it.
    let mut w = Watcher::start(
        &s.hubs,
        &[
            "--timeout",
            "0",
            "term",
            "watch",
            "A",
            "--tab",
            "run",
            "--screens-ms",
            "50",
            "--max-queued-bytes",
            "1024",
        ],
    );
    let opened = w.line("opened", |l| l["type"] == "opened");
    let first_id = opened["view_id"].as_str().unwrap().to_owned();
    let term = opened["members"][0]["terminal_id"]
        .as_str()
        .unwrap()
        .to_owned();
    wait_fake_views(&s.a, 1);
    let burst = format!("{}burst-end\r\n", ".".repeat(8000));
    s.a.call(
        "fake.output",
        json!({"session": "main", "terminal_id": "term-3", "text": burst}),
    );
    let r = w.line("recovered", |l| l["type"] == "recovered");
    assert_eq!(r["reason"], "event_overflow", "{r}");
    assert_eq!(r["count"], 1, "{r}");
    assert_ne!(r["view_id"].as_str().unwrap(), first_id);
    // The reopened view shows the current screen and goes on.
    w.line("the screen after the burst", |l| {
        l["type"] == "screens"
            && l["screens"][&term]["text"]
                .as_str()
                .is_some_and(|t| t.contains("burst-end"))
    });
    s.a.call(
        "fake.output",
        json!({"session": "main", "terminal_id": "term-3", "text": "after-recovery\r\n"}),
    );
    w.line("output after the recovery", |l| {
        l["type"] == "screens"
            && l["screens"][&term]["text"]
                .as_str()
                .is_some_and(|t| t.contains("after-recovery"))
    });
    assert!(w.seen.iter().all(|l| l["type"] != "closed"), "{:?}", w.seen);
    assert!(w.child.try_wait().unwrap().is_none(), "still watching");
    wait_fake_views(&s.a, 1);
}
