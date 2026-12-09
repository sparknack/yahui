//! Step Back and taking a branch from the window: on a small synthetic
//! recording (lines compared as written), then on every bundled recording
//! through the real readers (the README's invariant: going back to point k
//! leaves what seeking to k leaves, whatever the player did before).

use super::*;
use crate::bundle::bundle;
use serde_json::json;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use yahui_agents::agents::{self, AgentDef};
use yahui_agents::{Follower, Update};

#[derive(Default, Debug, Clone, PartialEq)]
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
                    {"match": {"answer": 1}, "play": ["alt"], "then": "p5", "note": "the other option"},
                    {"match": {"key": "tab"}, "play": ["oops"], "then": "stay"},
                    {"match": {"key": "x"}, "then": "p5"}]},
            {"id": "p4", "records": [{"id": "d"}], "screen": "busy", "status": "working"},
            {"id": "p5", "records": [{"id": "e"}], "screen": "idle", "status": "idle", "wait": true,
             "on": [{"match": {"contains": "again"}, "play": ["alt"]},
                    {"match": {"prompt": "*"}, "play": ["free"], "note": "any message"}]},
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
    home: PathBuf,
    p: Player,
    t: Term,
}

fn run(rec: &Arc<Recording>) -> Run {
    let d = tempfile::tempdir().unwrap();
    let home = d.path().join("h");
    FsSink::prepare(&home).unwrap();
    let p = Player::new(rec.clone(), FsSink::new(&home).unwrap());
    Run { _d: d, home, p, t: Term::default() }
}

impl Run {
    fn text(&self) -> String {
        std::fs::read_to_string(self.home.join("s/main.jsonl")).unwrap_or_default()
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

/// The player's state as a seek leaves it (the log and the generation
/// count what happened before).
fn shown(p: &Player) -> State {
    let mut s = p.state();
    s.log.clear();
    s.generation = 0;
    s
}

/// What seeking a fresh player to `k` leaves: the file, the terminal, the
/// state.
fn fresh(rec: &Arc<Recording>, k: usize) -> (String, Term, State) {
    let mut r = run(rec);
    r.p.seek(k, &mut r.t).unwrap();
    (r.text(), r.t.clone(), shown(&r.p))
}

fn same_as_a_seek(r: &Run, k: usize, what: &str) {
    let (text, term, state) = fresh(&r.p.rec, k);
    assert_eq!(r.p.position(), k, "{what}: position");
    assert_eq!(r.text(), text, "{what}: the file");
    assert_eq!(r.t, term, "{what}: the terminal");
    assert_eq!(shown(&r.p), state, "{what}: the state");
}

#[test]
fn seeking_to_the_current_point_is_a_fresh_seek() {
    let rec = rec();
    let mut r = run(&rec);
    r.p.seek(3, &mut r.t).unwrap();
    r.key("down");
    assert_eq!(r.p.state().dialog, Some((1, 2)));
    r.p.seek(3, &mut r.t).unwrap();
    same_as_a_seek(&r, 3, "the dialog again");
    assert_eq!(r.t.screen, "Q opt1");
}

#[test]
fn step_back_goes_to_the_point_before() {
    let rec = rec();
    let mut r = run(&rec);
    r.p.seek(6, &mut r.t).unwrap();
    assert_eq!(r.p.state().back_to, Some(5));
    for k in (0..6).rev() {
        assert!(r.p.back(&mut r.t).unwrap());
        // Past the waiting points (p5, ask) too.
        same_as_a_seek(&r, k, &format!("back to {k}"));
        assert_eq!(r.p.state().back_to, k.checked_sub(1));
    }
    // At the start: nothing to go back to.
    assert!(!r.p.back(&mut r.t).unwrap());
    same_as_a_seek(&r, 0, "at the start");
    // Played on: back stops playback, as a seek does.
    r.p.seek(4, &mut r.t).unwrap();
    r.p.set_playing(true);
    r.p.back(&mut r.t).unwrap();
    assert!(!r.p.is_playing());
    same_as_a_seek(&r, 3, "back while playing");
}

#[test]
fn step_back_from_a_branch_goes_back_where_it_left() {
    let rec = rec();
    // Option 2: `alt`, then on at p5 (p4 skipped).
    let mut r = run(&rec);
    r.p.seek(3, &mut r.t).unwrap();
    r.key("down");
    r.key("enter");
    assert_eq!(r.p.position(), 4);
    let s = r.p.state();
    assert_eq!((s.branch.clone(), s.fork, s.back_to), (vec!["alt".to_owned()], Some(Fork { point: 2, rule: 1 }), Some(3)));
    assert!(r.p.back(&mut r.t).unwrap());
    same_as_a_seek(&r, 3, "back from option 2's branch");
    assert_eq!(r.t.screen, "Q opt1");

    // Tab: `oops`, then back at the dialog (stay).
    r.key("tab");
    let s = r.p.state();
    assert_eq!((s.branch.clone(), s.fork, s.back_to, s.waiting), (vec!["oops".to_owned()], Some(Fork { point: 2, rule: 2 }), Some(3), true));
    r.p.back(&mut r.t).unwrap();
    same_as_a_seek(&r, 3, "back from the tab branch");

    // Answered, the branch's node not played yet.
    r.key("down");
    r.p.input(Input::Key { name: "enter".into() }, &mut r.t);
    assert_eq!((r.p.pending(), r.p.state().branch.len(), r.p.state().back_to), (1, 0, Some(3)));
    r.p.back(&mut r.t).unwrap();
    assert_eq!(r.p.pending(), 0);
    same_as_a_seek(&r, 3, "back before the branch's node");

    // A skip plays nothing: the point before.
    r.key("x");
    assert_eq!((r.p.position(), r.p.state().fork, r.p.state().back_to), (4, None, Some(3)));
    r.p.back(&mut r.t).unwrap();
    same_as_a_seek(&r, 3, "back from a skip");

    // A message the idle point's rule takes: back at that point.
    r.p.seek(5, &mut r.t).unwrap();
    r.send("what now");
    let s = r.p.state();
    assert_eq!((s.branch.clone(), s.fork, s.back_to), (vec!["free".to_owned()], Some(Fork { point: 4, rule: 1 }), Some(5)));
    r.p.back(&mut r.t).unwrap();
    same_as_a_seek(&r, 5, "back from a message's branch");

    // An unscripted answer (no rule, no fork): back at that point.
    r.p.seek(1, &mut r.t).unwrap();
    assert!(matches!(r.send("hi"), Reaction::Unscripted { .. }));
    let s = r.p.state();
    assert_eq!((s.branch.clone(), s.fork, s.back_to), (vec!["free".to_owned()], None, Some(1)));
    r.p.back(&mut r.t).unwrap();
    same_as_a_seek(&r, 1, "back from an unscripted answer");

    // Points played after a branch: the point before (as recorded).
    r.p.seek(3, &mut r.t).unwrap();
    r.key("down");
    r.key("enter");
    r.p.step(&mut r.t).unwrap();
    assert_eq!((r.p.position(), r.p.state().fork, r.p.state().back_to), (5, None, Some(4)));
    r.p.back(&mut r.t).unwrap();
    same_as_a_seek(&r, 4, "back after the branch rejoined");
}

#[test]
fn branches_are_the_rules_that_play_nodes() {
    let rec = rec();
    assert_eq!(
        branches(&rec.timeline[2]),
        vec![
            Branch { rule: 1, note: Some("the other option".into()), when: "answer 2".into(), takes: true },
            Branch { rule: 2, note: None, when: "key tab".into(), takes: true },
        ]
    );
    assert_eq!(
        branches(&rec.timeline[4]),
        vec![
            Branch { rule: 0, note: None, when: "prompt containing \"again\"".into(), takes: true },
            // Any message: the user types it.
            Branch { rule: 1, note: Some("any message".into()), when: "any prompt".into(), takes: false },
        ]
    );
    assert!(branches(&rec.timeline[0]).is_empty());
    let v = serde_json::to_value(&branches(&rec.timeline[2])[0]).unwrap();
    assert_eq!(v, json!({"rule": 1, "note": "the other option", "match": "answer 2", "takes": true}));
}

#[test]
fn taking_a_branch_is_the_choice_made() {
    let rec = rec();
    // Option 2 taken from the start: after the question, its selection on
    // option 2, the rule fired as Enter would.
    let mut r = run(&rec);
    let reaction = r.p.take(2, 1, "enter", &mut r.t).unwrap();
    assert!(matches!(&reaction, Reaction::Rule { at, played, .. } if at == "ask" && played == &["alt".to_owned()]), "{reaction:?}");
    let s = r.p.state();
    assert_eq!((s.index, s.fork, s.back_to, s.playing), (3, Some(Fork { point: 2, rule: 1 }), Some(3), true));
    assert_eq!(r.t.screen, "Q opt2");
    assert_eq!(s.log.last().map(|l| l.input.as_str()), Some("key enter"));
    r.p.settle(&mut r.t).unwrap();
    // As typed: down, Enter.
    let mut typed = run(&rec);
    typed.p.seek(3, &mut typed.t).unwrap();
    typed.key("down");
    typed.key("enter");
    assert_eq!(r.text(), typed.text());
    assert_eq!(r.t, typed.t);
    assert_eq!(shown(&r.p), shown(&typed.p));

    // A key branch that comes back to the dialog.
    r.p.take(2, 2, "enter", &mut r.t).unwrap();
    r.p.settle(&mut r.t).unwrap();
    let s = r.p.state();
    assert_eq!((s.index, s.at.as_deref(), s.waiting, s.fork), (3, Some("oops"), true, Some(Fork { point: 2, rule: 2 })));
    assert!(r.text().lines().last().is_some_and(|l| l.contains("\"id\":\"oops-0\"")), "{}", r.text());

    // A prompt rule: the text it looks for, sent with the submit key.
    r.p.take(4, 0, "ctrl+s", &mut r.t).unwrap();
    assert_eq!(r.p.state().log.last().map(|l| l.input.as_str()), Some("prompt \"again\" + ctrl+s"));
    r.p.settle(&mut r.t).unwrap();
    assert!(r.text().contains("\"id\":\"alt-1\"") && r.text().contains("\"text\":\"again\""), "{}", r.text());

    // Any message: the user's own, not taken. Nor are rules that do not exist.
    assert!(r.p.take(4, 1, "enter", &mut r.t).is_err());
    assert!(r.p.take(4, 2, "enter", &mut r.t).is_err());
    assert!(r.p.take(9, 0, "enter", &mut r.t).is_err());
}

// The bundled recordings through the real readers.

fn def(rec: &Recording) -> &'static AgentDef {
    agents::find(&rec.agent).unwrap_or_else(|| panic!("{}: unknown agent {}", rec.id, rec.agent))
}

fn follower(rec: &Recording, home: &Path) -> Follower {
    let d = def(rec);
    match &rec.db {
        Some(db) => Follower::opencode(home.join(&db.path), &db.session, d.factory, "testrun-gen".into()),
        None => Follower::with_base(home.join(&rec.files["main"].path), d.factory, "testrun-gen".into()),
    }
}

fn drain(f: &mut Follower) {
    for _ in 0..1000 {
        if let Update::Nothing = f.poll().unwrap() {
            return;
        }
    }
    panic!("the reader never settles");
}

fn without_revision(mut v: Value) -> Value {
    if let Some(o) = v.as_object_mut() {
        o.remove("revision");
    }
    v
}

/// The protocol state of a reader, as `tests/recordings.rs` compares it:
/// items and turns (revisions aside), session info, live facts, sub-agent
/// conversations; the generation replaced.
fn protocol(f: &Follower, d: &AgentDef) -> Vec<String> {
    let gen = f.generation().to_owned();
    let p = f.projection();
    let mut out = vec![format!("info {}", serde_json::to_string(p.info()).unwrap()), format!("facts {:?}", p.facts())];
    for t in p.turns_in_order() {
        out.push(format!("turn {}", without_revision(serde_json::to_value(t).unwrap())));
    }
    for i in p.items_in_order() {
        out.push(format!("item {}", without_revision(serde_json::to_value(i).unwrap())));
    }
    for c in f.children() {
        let mut cf = Follower::with_base(&c.path, d.factory, "c".into());
        drain(&mut cf);
        out.push(format!("child {} launched_by={:?}", c.key, c.launched_by));
        out.extend(protocol(&cf, d).into_iter().map(|l| format!("  {l}")));
    }
    out.into_iter().map(|l| l.replace(&gen, "<generation>")).collect()
}

/// What a fresh player seeking to `k` leaves, read once, by point.
struct Seeks {
    rec: Arc<Recording>,
    at: HashMap<usize, (Vec<String>, Term, State)>,
}

impl Seeks {
    fn at(&mut self, k: usize) -> &(Vec<String>, Term, State) {
        let rec = self.rec.clone();
        self.at.entry(k).or_insert_with(|| {
            let mut r = run(&rec);
            r.p.seek(k, &mut r.t).unwrap();
            let mut f = follower(&rec, &r.home);
            drain(&mut f);
            (protocol(&f, def(&rec)), r.t.clone(), shown(&r.p))
        })
    }
}

/// Every Step Back the window can make in `rec`: from the end to the
/// start, then from inside every branch it can take and after every message
/// a waiting point answers with a branch. `after(run, Some(k), what)` after
/// each (k: where it went), `after(run, None, what)` after the other moves.
fn step_backs(rec: &Arc<Recording>, mut after: impl FnMut(&Run, Option<usize>, &str)) {
    let n = rec.timeline.len();
    let mut live = run(rec);
    live.p.seek(n, &mut live.t).unwrap();
    after(&live, None, "the end");
    for k in (0..n).rev() {
        assert!(live.p.back(&mut live.t).unwrap());
        after(&live, Some(k), &format!("back to {k}"));
    }
    for (i, point) in rec.timeline.iter().enumerate() {
        for b in branches(point).iter().filter(|b| b.takes) {
            let what = format!("{} rule {} ({})", point.id, b.rule, b.note.as_deref().unwrap_or(&b.when));
            live.p.take(i, b.rule, "enter", &mut live.t).unwrap();
            live.p.settle(&mut live.t).unwrap();
            let s = live.p.state();
            assert_eq!((s.fork, s.back_to), (Some(Fork { point: i, rule: b.rule }), Some(i + 1)), "{}: {what}", rec.id);
            after(&live, None, &what);
            assert!(live.p.back(&mut live.t).unwrap());
            after(&live, Some(i + 1), &format!("back from {what}"));
        }
        // A message at a point that waits without a dialog: a rule's
        // branch or the unscripted answer.
        if point.wait && point.dialog.is_none() {
            live.p.seek(i + 1, &mut live.t).unwrap();
            live.p.input(Input::Prompt { text: "Something else entirely".into(), key: "enter".into() }, &mut live.t);
            live.p.settle(&mut live.t).unwrap();
            if !live.p.state().branch.is_empty() {
                assert_eq!(live.p.state().back_to, Some(i + 1), "{}: a message at {}", rec.id, point.id);
                after(&live, None, "a message");
                assert!(live.p.back(&mut live.t).unwrap());
                after(&live, Some(i + 1), &format!("back from a message at {}", point.id));
            }
        }
    }
}

/// Step Back is a seek: after each one, the files read once, the terminal
/// and the player's state are what a fresh player seeking to the same point
/// leaves (past waiting points, out of branches, out of unscripted answers).
#[test]
fn stepping_back_leaves_what_seeking_leaves_in_every_recording() {
    for rec in bundle().recordings.iter() {
        let d = def(rec);
        let mut seeks = Seeks { rec: rec.clone(), at: HashMap::new() };
        step_backs(rec, |live, k, what| {
            let Some(k) = k else { return };
            let (state, term, shown_state) = seeks.at(k);
            assert_eq!(live.p.position(), k, "{}: {what}", rec.id);
            let mut once = follower(rec, &live.home);
            drain(&mut once);
            assert_eq!(&protocol(&once, d), state, "{}: {what}: the files", rec.id);
            assert_eq!(&live.t, term, "{}: {what}: the terminal", rec.id);
            assert_eq!(&shown(&live.p), shown_state, "{}: {what}: the player's state", rec.id);
        });
    }
}

/// The README's invariant at every Step Back: a reader that followed the
/// player through it all (as the source's does) holds what one read of a
/// fresh seek holds.
#[test]
fn a_reader_that_followed_every_step_back_holds_what_one_read_holds() {
    let mut differ = Vec::new();
    for rec in bundle().recordings.iter() {
        let d = def(rec);
        let mut seeks = Seeks { rec: rec.clone(), at: HashMap::new() };
        let mut followed: Option<Follower> = None;
        step_backs(rec, |live, k, what| {
            let f = followed.get_or_insert_with(|| follower(rec, &live.home));
            drain(f);
            let Some(k) = k else { return };
            let got = protocol(f, d);
            let (want, ..) = seeks.at(k);
            if &got != want {
                let first = got.iter().zip(want).find(|(a, b)| a != b).map(|(a, b)| format!("\n    followed: {a}\n    one read: {b}"));
                differ.push(format!("{}: {what}{}", rec.id, first.unwrap_or_else(|| format!(" ({} lines, {} read once)", got.len(), want.len()))));
            }
        });
    }
    assert!(differ.is_empty(), "the followed reader differs from one read after {} steps back:\n{}", differ.len(), differ.join("\n"));
}
