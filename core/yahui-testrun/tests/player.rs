//! The player's semantics on a small synthetic recording (no agent format
//! involved: lines are compared as written).

use serde_json::json;
use std::os::unix::fs::MetadataExt;
use std::sync::Arc;
use std::time::Duration;
use yahui_testrun::{FsSink, Input, Player, Reaction, Recording, Surface};

#[derive(Default)]
struct Term {
    screen: String,
    status: String,
    title: String,
}

impl Surface for Term {
    fn screen(&mut self, frame: &str) {
        self.screen = frame.to_owned();
    }
    fn status(&mut self, state: &str) {
        self.status = state.to_owned();
    }
    fn title(&mut self, t: &str) {
        self.title = t.to_owned();
    }
}

fn rec() -> Arc<Recording> {
    let r: Recording = serde_json::from_value(json!({
        "id": "t", "agent": "claude", "name": "t",
        "terminal": {"argv": ["x"], "title": "T", "cwd": "w", "report": {"file": "main"}},
        "files": {"main": {"path": "s/main.jsonl", "chain": {"id": "id", "parent": "parent"}, "clock": {"field": "ts", "format": "epoch_ms"}}},
        "screens": {"idle": "IDLE", "busy": "BUSY", "q1": "Q opt1", "q2": "Q opt2", "oops": "OOPS"},
        "start": "2026-01-01T00:00:00Z",
        "initial": {"screen": "idle", "status": "idle"},
        "timeline": [
            {"id": "p1", "records": [{"id": "a"}], "screen": "busy", "status": "working", "title": "T1"},
            {"id": "p2", "records": [{"id": "b"}], "gap_ms": 1000},
            {"id": "ask", "records": [{"id": "c"}], "status": "blocked", "wait": true, "dialog": {"screens": ["q1", "q2"]},
             "on": [{"match": {"answer": 0}},
                    {"match": {"answer": 1}, "play": ["alt"], "then": "p5"},
                    {"match": {"key": "tab"}, "play": ["oops"], "then": "stay"},
                    {"match": {"key": "x"}, "then": "p5"},
                    {"match": {"key": "space", "selected": 1}, "then": "p5"}]},
            {"id": "p4", "records": [{"id": "d"}], "screen": "busy", "status": "working"},
            {"id": "p5", "records": [{"id": "e"}], "screen": "idle", "status": "idle", "wait": true,
             "on": [{"match": {"contains": "again"}, "play": ["alt"]}]},
            {"id": "p6", "records": [{"id": "f"}]}
        ],
        "nodes": {
            "alt": {"id": "alt", "records": [{"id": "alt-{{n}}", "text": "{{text}}"}], "screen": "busy", "status": "working"},
            "oops": {"id": "oops", "records": [{"id": "oops-{{n}}"}], "screen": "oops"},
            "free": {"id": "free", "records": [{"id": "free-{{n}}", "said": "{{text}}"}], "screen": "idle", "status": "idle"}
        },
        "unscripted": ["free"]
    }))
    .unwrap();
    r.check().unwrap();
    Arc::new(r)
}

struct Run {
    _d: tempfile::TempDir,
    home: std::path::PathBuf,
    p: Player,
    t: Term,
}

fn start() -> Run {
    let d = tempfile::tempdir().unwrap();
    let home = d.path().join("h");
    FsSink::prepare(&home).unwrap();
    let p = Player::new(rec(), FsSink::new(&home).unwrap());
    Run { _d: d, home, p, t: Term::default() }
}

impl Run {
    fn ids(&self) -> Vec<String> {
        std::fs::read_to_string(self.home.join("s/main.jsonl"))
            .unwrap_or_default()
            .lines()
            .map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap()["id"].as_str().unwrap().to_owned())
            .collect()
    }
    fn inode(&self) -> u64 {
        std::fs::metadata(self.home.join("s/main.jsonl")).unwrap().ino()
    }
    fn key(&mut self, k: &str) -> Reaction {
        let r = self.p.input(Input::Key { name: k.into() }, &mut self.t);
        self.p.settle(&mut self.t).unwrap();
        r
    }
    fn send(&mut self, text: &str) -> Reaction {
        let r = self.p.input(Input::Prompt { text: text.into(), key: "enter".into() }, &mut self.t);
        self.p.settle(&mut self.t).unwrap();
        r
    }
}

#[test]
fn a_home_needs_the_marker_and_paths_stay_inside() {
    let d = tempfile::tempdir().unwrap();
    assert!(FsSink::new(d.path()).is_err());
    FsSink::prepare(d.path()).unwrap();
    let s = FsSink::new(d.path()).unwrap();
    assert!(s.path("/etc/passwd").is_err());
    assert!(s.path("a/../../x").is_err());
    assert!(s.path("a/b").unwrap().starts_with(d.path()));
}

#[test]
fn records_get_base_chain_and_clock() {
    let mut r = start();
    r.p.seek(2, &mut r.t).unwrap();
    let text = std::fs::read_to_string(r.home.join("s/main.jsonl")).unwrap();
    let lines: Vec<serde_json::Value> = text.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(lines[0]["parent"], serde_json::Value::Null);
    assert_eq!(lines[1]["parent"], "a");
    // 700 ms default gap before p1, then 1000 before p2.
    let t0 = 1_767_225_600_000_i64;
    assert_eq!(lines[0]["ts"], t0 + 700);
    assert_eq!(lines[1]["ts"], t0 + 1700);
    assert_eq!((r.t.screen.as_str(), r.t.status.as_str(), r.t.title.as_str()), ("BUSY", "working", "T1"));
}

#[test]
fn seeking_ahead_appends_and_back_rebuilds_as_a_new_file() {
    let mut r = start();
    r.p.seek(1, &mut r.t).unwrap();
    let ino = r.inode();
    let g = r.p.state().generation;
    r.p.seek(4, &mut r.t).unwrap();
    assert_eq!(r.ids(), ["a", "b", "c", "d"]);
    assert_eq!(r.inode(), ino, "ahead on the recorded path: appended");
    assert_eq!(r.p.state().generation, g);
    r.p.seek(2, &mut r.t).unwrap();
    assert_eq!(r.ids(), ["a", "b"]);
    assert_ne!(r.inode(), ino, "back: a new file");
    assert_eq!(r.p.state().generation, g + 1);
    // Seeking to 0 shows the initial terminal and the recording's title.
    r.p.seek(0, &mut r.t).unwrap();
    assert_eq!((r.t.screen.as_str(), r.t.status.as_str(), r.t.title.as_str()), ("IDLE", "idle", "T"));
    assert!(r.ids().is_empty());
}

#[test]
fn a_dialog_moves_answers_and_branches() {
    let mut r = start();
    r.p.seek(3, &mut r.t).unwrap();
    assert!(r.p.waiting());
    assert_eq!(r.t.screen, "Q opt1");
    assert_eq!(r.key("down"), Reaction::Moved { selected: 1 });
    assert_eq!(r.t.screen, "Q opt2");
    assert_eq!(r.key("down"), Reaction::Moved { selected: 1 }, "the last option stays selected");
    assert!(matches!(r.key("enter"), Reaction::Rule { .. }));
    // Option 2 played `alt`, then went on at p5 (p4 skipped).
    assert_eq!(r.ids(), ["a", "b", "c", "alt-0"]);
    assert_eq!(r.p.position(), 4);
    r.p.run(&mut r.t).unwrap();
    assert_eq!(r.ids(), ["a", "b", "c", "alt-0", "e"]);
    assert!(r.p.waiting());
    // The skipped point means the files left the recorded path: going
    // forward again rebuilds them as recorded.
    r.p.seek(6, &mut r.t).unwrap();
    assert_eq!(r.ids(), ["a", "b", "c", "d", "e", "f"]);
}

/// A key on one option only (Space ticks the option under the cursor).
#[test]
fn a_key_on_the_selected_option() {
    let mut r = start();
    r.p.seek(3, &mut r.t).unwrap();
    assert!(matches!(r.key("space"), Reaction::Ignored { .. }), "not on option 2");
    assert_eq!(r.key("down"), Reaction::Moved { selected: 1 });
    assert!(matches!(r.key("space"), Reaction::Rule { .. }));
    r.p.run(&mut r.t).unwrap();
    assert_eq!(r.ids(), ["a", "b", "c", "e"]);
}

#[test]
fn the_recorded_answer_continues_and_stay_comes_back() {
    let mut r = start();
    r.p.seek(3, &mut r.t).unwrap();
    // Tab: a node, then back at the dialog with its default selection.
    r.key("down");
    assert!(matches!(r.key("tab"), Reaction::Rule { .. }));
    assert_eq!(r.t.screen, "Q opt1");
    assert!(r.p.waiting());
    assert_eq!(r.p.state().dialog, Some((0, 2)));
    // A key without a rule is ignored; so is a prompt at a dialog.
    assert!(matches!(r.key("z"), Reaction::Ignored { .. }));
    assert!(matches!(r.send("hello"), Reaction::Ignored { .. }));
    // Enter on option 1: the recorded path.
    assert!(matches!(r.key("enter"), Reaction::Rule { .. }));
    assert!(!r.p.waiting());
    r.p.run(&mut r.t).unwrap();
    assert_eq!(r.ids(), ["a", "b", "c", "oops-0", "d", "e"]);
    // A skip without played nodes also leaves the recorded path.
    let mut r = start();
    r.p.seek(3, &mut r.t).unwrap();
    r.key("x");
    assert_eq!(r.p.position(), 4);
    r.p.run(&mut r.t).unwrap();
    assert_eq!(r.ids(), ["a", "b", "c", "e"]);
    r.p.seek(6, &mut r.t).unwrap();
    assert_eq!(r.ids(), ["a", "b", "c", "d", "e", "f"]);
}

#[test]
fn an_unscripted_message_is_answered_and_the_point_still_waits() {
    let mut r = start();
    r.p.seek(5, &mut r.t).unwrap();
    assert!(r.p.waiting());
    assert!(matches!(r.send("what now"), Reaction::Unscripted { .. }));
    assert!(r.p.waiting(), "p5 still waits for its own input");
    assert_eq!(r.t.screen, "IDLE");
    // Its rule still applies; templates count messages.
    assert!(matches!(r.send("again please"), Reaction::Rule { .. }));
    r.p.run(&mut r.t).unwrap();
    let text = std::fs::read_to_string(r.home.join("s/main.jsonl")).unwrap();
    assert!(text.contains(r#""id":"free-1""#) && text.contains(r#""said":"what now""#), "{text}");
    assert!(text.contains(r#""id":"alt-2""#) && text.contains(r#""text":"again please""#), "{text}");
    assert!(r.p.state().ended);
}

#[test]
fn playback_timing_and_end() {
    let mut r = start();
    r.p.seek(0, &mut r.t).unwrap();
    assert_eq!(r.p.due(), None, "paused");
    r.p.set_playing(true);
    assert_eq!(r.p.due(), Some(Duration::from_millis(700)));
    r.p.set_speed(2.0);
    assert_eq!(r.p.due(), Some(Duration::from_millis(350)));
    r.p.set_speed(100.0);
    assert_eq!(r.p.state().speed, 16.0);
    r.p.set_speed(1.0);
    while r.p.advance(&mut r.t).unwrap() {}
    assert_eq!(r.p.position(), 3, "stops at the waiting point");
    assert_eq!(r.p.due(), None);
    // Step passes a waiting point on the recorded path.
    assert!(r.p.step(&mut r.t).unwrap());
    assert_eq!(r.ids(), ["a", "b", "c", "d"]);
    r.p.restart(&mut r.t).unwrap();
    assert!(r.p.is_playing());
    assert_eq!(r.p.position(), 0);
    r.p.seek(6, &mut r.t).unwrap();
    r.p.set_playing(true);
    assert!(!r.p.advance(&mut r.t).unwrap());
    assert!(!r.p.is_playing(), "the end stops playback");
}

#[test]
fn templates_escape_raw_lines_and_give_numbers() {
    let mut v = serde_json::to_value(&*rec()).unwrap();
    v["nodes"]["free"]["records"] = json!([r#"{"id":"raw-{{n}}","said":"{{text}}"}"#, {"id": "num", "step": "{{n:int}}"}]);
    let r: Recording = serde_json::from_value(v).unwrap();
    let d = tempfile::tempdir().unwrap();
    FsSink::prepare(d.path()).unwrap();
    let mut p = Player::new(Arc::new(r), FsSink::new(d.path()).unwrap());
    let mut t = Term::default();
    p.seek(6, &mut t).unwrap();
    p.input(Input::Prompt { text: "say \"hi\"\nthen \\ go".into(), key: "enter".into() }, &mut t);
    p.settle(&mut t).unwrap();
    let text = std::fs::read_to_string(d.path().join("s/main.jsonl")).unwrap();
    let lines: Vec<serde_json::Value> = text.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    let n = lines.len();
    assert_eq!(lines[n - 2]["said"], "say \"hi\"\nthen \\ go");
    assert_eq!(lines[n - 1]["step"], 1);
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64
}

/// With the live clock (the Test Run window) the recording plays now: the
/// clock is moved so that the point sought lands at the wall clock, and
/// every time the file declares in its records (`times`, JSON pointers;
/// epoch seconds, epoch milliseconds or RFC 3339 as written) moves with it,
/// so it stays as far from its record as recorded. Without it (the tests)
/// everything is written as recorded.
#[test]
fn the_live_clock_moves_the_recorded_times_to_now() {
    let mut v = serde_json::to_value(&*rec()).unwrap();
    v["files"]["main"]["times"] = json!(["/due/s", "/due/ms", "/due/iso", "/due/iso_ms"]);
    // Recorded at 2026-01-01T00:00:01.700Z (p2): due an hour later.
    v["timeline"][1]["records"] = json!([{"id": "b", "due": {"s": 1_767_229_201, "ms": 1_767_229_201_700_i64, "iso": "2026-01-01T01:00:01Z", "iso_ms": "2026-01-01T01:00:01.700Z"}}]);
    let r = Arc::new(serde_json::from_value::<Recording>(v).unwrap());
    let read = |live: bool| {
        let d = tempfile::tempdir().unwrap();
        FsSink::prepare(d.path()).unwrap();
        let mut p = Player::new(r.clone(), FsSink::new(d.path()).unwrap());
        p.set_live_clock(live);
        let before = now_ms();
        p.seek(2, &mut Term::default()).unwrap();
        let after = now_ms();
        let text = std::fs::read_to_string(d.path().join("s/main.jsonl")).unwrap();
        let lines: Vec<serde_json::Value> = text.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        (lines, before, after)
    };
    let (rec_lines, ..) = read(false);
    assert_eq!(rec_lines[1]["due"]["s"], 1_767_229_201_i64, "the tests keep the recorded times");
    assert_eq!(rec_lines[1]["ts"], 1_767_225_601_700_i64);

    let (lines, before, after) = read(true);
    let ts = lines[1]["ts"].as_i64().unwrap();
    assert!((before..=after).contains(&ts), "the point sought is now: {ts} not in {before}..={after}");
    assert_eq!(lines[0]["ts"].as_i64().unwrap(), ts - 1000, "the points before it keep their gaps");
    // Due an hour after the record (the whole-second forms 0.7 s less).
    let due = &lines[1]["due"];
    let (at, whole) = (ts + 3_600_000, ts + 3_600_000 - 700);
    assert_eq!(due["ms"].as_i64().unwrap(), at);
    assert_eq!(due["iso_ms"], yahui_testrun::clock::format(at, "iso_ms"));
    assert_eq!(due["s"].as_i64().unwrap(), whole.div_euclid(1000));
    assert_eq!(due["iso"], yahui_testrun::clock::format(whole, "iso"));
}

/// A record that holds its own clock field (written with its time, as a
/// session header is): on the live clock that time moves like the ones the
/// clock fills in.
#[test]
fn the_live_clock_moves_a_records_own_clock_field() {
    let mut v = serde_json::to_value(&*rec()).unwrap();
    // p1 as recorded: 2026-01-01T00:00:00.700Z.
    v["timeline"][0]["records"] = json!([{"id": "a", "ts": 1_767_225_600_700_i64}]);
    let r = Arc::new(serde_json::from_value::<Recording>(v).unwrap());
    let d = tempfile::tempdir().unwrap();
    FsSink::prepare(d.path()).unwrap();
    let mut p = Player::new(r, FsSink::new(d.path()).unwrap());
    p.set_live_clock(true);
    p.seek(2, &mut Term::default()).unwrap();
    let text = std::fs::read_to_string(d.path().join("s/main.jsonl")).unwrap();
    let lines: Vec<serde_json::Value> = text.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(lines[0]["ts"].as_i64().unwrap(), lines[1]["ts"].as_i64().unwrap() - 1000, "as far before the next record as recorded");
}
