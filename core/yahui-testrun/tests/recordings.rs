//! Every recording, through the real readers and screen readers of
//! `yahui-agents`:
//!
//! - the recording is well formed, and the matrix it names agrees with it;
//! - every dialog screen reads as a dialog with the option the recording
//!   says is selected (a question form's screens in ↑/↓ order, its "Next"
//!   / "Submit" row one of them); every idle screen reads as an empty input
//!   box;
//! - replaying to point k (a rebuild) leaves what reading the first k points
//!   once leaves, and what a reader following the playback holds at k;
//!   seeking back and forward again ends in the same state;
//! - every interaction path, typed as the adapter types it (the arrow keys
//!   `answer_steps` computes from the screen, the agent's submit and stop
//!   keys), reacts as the recording says;
//! - the conversation the reader makes of it matches the checked-in
//!   expectation (`data/expected/<recording>.txt`; regenerate
//!   with `YAHUI_TESTRUN_BLESS=1` and review the difference).

use serde_json::Value;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use yahui_agents::agents::{self, AgentDef};
use yahui_agents::screen::pages::{self, FormWalk};
use yahui_agents::screen::{answer_steps, arrows_for, AnswerStep, Dialog, Move, Screen, ScreenState, Walk};
use yahui_agents::{Facts, Follower, Update};
use yahui_protocol::agent::AnswerItem;
use yahui_testrun::bundle::{self, bundle};
use yahui_testrun::model::{Action, PathSpec, Pick};
use yahui_testrun::{FsSink, Input, Player, Reaction, Recording, Surface};

#[derive(Default)]
struct Term {
    screen: String,
    status: String,
}

impl Surface for Term {
    fn screen(&mut self, frame: &str) {
        self.screen = frame.to_owned();
    }
    fn status(&mut self, state: &str) {
        self.status = state.to_owned();
    }
}

/// `YAHUI_TESTRUN_ONLY=codex,pi`: only those agents' recordings and matrix
/// groups (while one agent's recordings are being written).
fn only(agent: &str) -> bool {
    match std::env::var("YAHUI_TESTRUN_ONLY") {
        Ok(v) if !v.is_empty() => v.split(',').any(|a| a.trim() == agent),
        _ => true,
    }
}

fn recordings() -> Vec<std::sync::Arc<Recording>> {
    bundle().recordings.iter().filter(|r| only(&r.agent)).cloned().collect()
}

fn def(rec: &Recording) -> &'static AgentDef {
    agents::find(&rec.agent).unwrap_or_else(|| panic!("{}: unknown agent {}", rec.id, rec.agent))
}

struct Run {
    _dir: tempfile::TempDir,
    home: PathBuf,
    player: Player,
    term: Term,
}

fn start(rec: &std::sync::Arc<Recording>) -> Run {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    FsSink::prepare(&home).unwrap();
    let player = Player::new(rec.clone(), FsSink::new(&home).unwrap());
    Run { _dir: dir, home, player, term: Term::default() }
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

fn read_once(rec: &Recording, home: &Path) -> Follower {
    let mut f = follower(rec, home);
    drain(&mut f);
    f
}

/// Readers judge times against the clock (a usage limit's reset, a
/// schedule's next time); this thread's readers read on the recording's own
/// clock where `run` stands, so what they make of a recording does not
/// depend on when the test runs.
fn clock_at(run: &Run) {
    yahui_agents::codex::clock::set_unix_ms(run.player.clock_ms());
}

fn without_revision(mut v: Value) -> Value {
    if let Some(o) = v.as_object_mut() {
        o.remove("revision");
    }
    v
}

/// The protocol state of a reader: items and turns (revisions aside: they
/// count changes, which differ between one read and a followed one; the
/// generation aside: a followed reader that started over has another one,
/// which content references carry), session info and live facts; sub-agent
/// conversations likewise.
fn state(f: &Follower, d: &AgentDef) -> Vec<String> {
    let gen = f.generation().to_owned();
    state_of(f, d).into_iter().map(|l| l.replace(&gen, "<generation>")).collect()
}

fn state_of(f: &Follower, d: &AgentDef) -> Vec<String> {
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
        out.extend(state(&cf, d).into_iter().map(|l| format!("  {l}")));
    }
    out
}

fn short(v: &Value, max: usize) -> String {
    let s = v.to_string();
    if s.chars().count() > max {
        format!("{}…", s.chars().take(max).collect::<String>())
    } else {
        s
    }
}

/// A field of a pretty `Debug` line that holds nothing: `None`, `false`,
/// an empty list or map. A map's entries (quoted keys) and a tuple's
/// elements are not fields.
fn holds_nothing(line: &str) -> bool {
    line.split_once(": ").is_some_and(|(k, v)| k.bytes().all(|b| b == b'_' || b.is_ascii_alphanumeric()) && matches!(v, "None," | "false," | "[]," | "{},"))
}

/// Appends a line of the pretty `Debug` form to `s`, folding it back into
/// one line.
fn fold(s: &mut String, line: &str) {
    let closes = line.starts_with(['}', ')', ']']);
    if closes && s.ends_with(',') {
        s.pop();
    }
    if !(s.ends_with(['(', '[']) || line.starts_with([')', ']'])) {
        s.push(' ');
    }
    s.push_str(line);
}

/// The facts, complete: their pretty `Debug` form (each field and each
/// entry on a line of its own; a string never spans lines) with every field
/// that holds nothing left out at any depth, folded back into one line per
/// top-level field, or per entry of a top-level list or map:
/// `facts.<field> <value>`. A field that holds nothing prints nothing, so a
/// new field changes only the lines where it holds something.
fn facts(f: &Facts) -> Vec<String> {
    let text = format!("{f:#?}");
    let mut out: Vec<String> = Vec::new();
    let (mut field, mut list) = ("", false);
    for line in text.lines() {
        let depth = line.len() - line.trim_start().len();
        let l = line.trim();
        if depth == 0 || holds_nothing(l) {
            continue;
        }
        match (depth, l.starts_with(['}', ')', ']'])) {
            (4, false) => {
                let (name, value) = l.split_once(": ").expect("a field");
                (field, list) = (name, matches!(value, "{" | "["));
                if !list {
                    out.push(format!("facts.{field}"));
                    fold(out.last_mut().unwrap(), value);
                }
            }
            // The end of a top-level list or map.
            (4, true) if list => {}
            (8, false) if list => {
                out.push(format!("facts.{field}"));
                fold(out.last_mut().unwrap(), l);
            }
            _ => fold(out.last_mut().expect("a field before its value"), l),
        }
    }
    out.into_iter().map(|s| s.strip_suffix(',').map(str::to_owned).unwrap_or(s)).collect()
}

/// A readable account of the conversation: one line per item, cut at
/// `max` characters; the session info and the facts complete, one line per
/// field or per entry of a list. The info is its wire form, which leaves
/// out what holds nothing: `info.<field> <value>`.
fn account(f: &Follower, d: &AgentDef, indent: &str, max: usize) -> Vec<String> {
    let p = f.projection();
    let mut out = Vec::new();
    if let Value::Object(info) = serde_json::to_value(p.info()).unwrap() {
        for (k, v) in info {
            match v {
                Value::Array(a) => out.extend(a.iter().map(|e| format!("{indent}info.{k} {e}"))),
                v => out.push(format!("{indent}info.{k} {v}")),
            }
        }
    }
    out.extend(facts(p.facts()).into_iter().map(|l| format!("{indent}{l}")));
    for t in p.turns_in_order() {
        let v = serde_json::to_value(t).unwrap();
        out.push(format!("{indent}turn {} {} {}", v["id"].as_str().unwrap_or(""), v["state"], v.get("outcome").map(|o| o.to_string()).unwrap_or_default()));
    }
    for i in p.items_in_order() {
        let mut v = serde_json::to_value(i).unwrap();
        let o = v.as_object_mut().unwrap();
        let kind = o.remove("kind").and_then(|k| k.as_str().map(str::to_owned)).unwrap_or_default();
        let id = o.remove("id").and_then(|k| k.as_str().map(str::to_owned)).unwrap_or_default();
        for k in ["position", "revision", "created_at", "turn_id"] {
            o.remove(k);
        }
        out.push(format!("{indent}{kind} {id} {}", short(&v, max)));
    }
    for c in f.children() {
        let mut cf = Follower::with_base(&c.path, d.factory, "c".into());
        drain(&mut cf);
        out.push(format!("{indent}child {}", c.key));
        out.extend(account(&cf, d, &format!("{indent}  "), max));
    }
    out
}

fn read_screen(text: &str) -> Screen {
    if text.contains('\x1b') {
        Screen::from_ansi(text)
    } else {
        Screen::from_text(text)
    }
}

fn screen_state(d: &AgentDef, text: &str) -> Option<ScreenState> {
    d.screen.map(|r| r(&read_screen(text)))
}

#[test]
fn recordings_are_well_formed() {
    let recs = recordings();
    let mut ids = BTreeSet::new();
    for r in &recs {
        assert!(ids.insert(r.id.clone()), "two recordings named {}", r.id);
        r.check().unwrap();
        def(r);
    }
}

/// Every type the matrix lists for an agent is either shown by a recording
/// (`renders`, or `unsupported` when Yahui shows it as unsupported) or says
/// why not (`na`, `not_done` with a note); every cell a recording names is
/// in the matrix.
#[test]
fn matrix_and_recordings_agree() {
    let b = bundle();
    let known: BTreeSet<&str> = b.matrix.groups.iter().flat_map(|g| g.types.iter().map(|t| t.id.as_str())).collect();
    for r in b.recordings.iter().filter(|r| only(&r.agent)) {
        for c in r.covered() {
            assert!(known.contains(c.as_str()), "{}: covers {c}, which the matrix does not list", r.id);
            let group = b.matrix.groups.iter().find(|g| g.types.iter().any(|t| t.id == c)).unwrap();
            assert!(!group.agent || group.group == r.agent, "{}: covers {c}, a type of {}", r.id, group.group);
        }
    }
    let mut problems = Vec::new();
    for g in b.matrix.groups.iter().filter(|g| g.agent && only(&g.group)) {
        for t in &g.types {
            let place = bundle::place(&t.id, &g.group);
            match (t.result.as_deref(), &place) {
                (Some("renders") | Some("unsupported"), Some(_)) => {}
                (Some("na") | Some("not_done"), None) if !t.note.is_empty() => {}
                (r, p) => problems.push(format!("{} ({}): result {r:?}, shown at {:?}", t.id, t.name, p.as_ref().map(|p| &p.point))),
            }
        }
    }
    assert!(problems.is_empty(), "matrix.json and the recordings disagree:\n{}", problems.join("\n"));
}

/// The cursor's place in ↑/↓ order: the selected option, or on a question
/// form that takes several choices its "Next" / "Submit" row, which comes
/// after the write-in row.
fn position(d: &Dialog) -> Option<usize> {
    let next = d.pages.as_ref().filter(|p| p.next_row.is_some()).and_then(|p| p.write_in);
    match (d.on_submit, d.selected, next) {
        (true, _, Some(w)) => Some(w + 1),
        (false, Some(s), Some(w)) if s > w => Some(s + 1),
        (false, s, _) => s,
        (true, _, None) => None,
    }
}

#[test]
fn screens_read_as_the_recording_says() {
    for r in recordings() {
        let d = def(&r);
        if d.screen.is_none() {
            continue;
        }
        for n in r.timeline.iter().chain(r.nodes.values()) {
            if let Some(dlg) = &n.dialog {
                for (i, name) in dlg.screens.iter().enumerate() {
                    let st = screen_state(d, &r.screens[name]).unwrap();
                    let shown = st.dialog().unwrap_or_else(|| panic!("{}: {}: screen {name} reads as {:?}", r.id, n.id, st));
                    assert_eq!(position(shown), Some(i), "{}: {}: screen {name} selects {:?}", r.id, n.id, shown.selected);
                    assert_eq!(shown.horizontal, dlg.horizontal, "{}: {}: screen {name}", r.id, n.id);
                }
            }
            if let (Some(s), Some("idle" | "done")) = (&n.screen, n.status.as_deref()) {
                let st = screen_state(d, &r.screens[s]).unwrap();
                assert_eq!(st.word(), "input_empty", "{}: {}: idle screen {s} reads as {:?}", r.id, n.id, st);
            }
        }
    }
}

#[test]
fn replay_equals_one_read_and_the_followed_read() {
    for r in recordings() {
        let d = def(&r);
        let n = r.timeline.len();
        // One player stepping through the recording, followed by a reader.
        let mut live = start(&r);
        live.player.seek(0, &mut live.term).unwrap();
        let mut followed = follower(&r, &live.home);
        clock_at(&live);
        drain(&mut followed);
        let mut at_k = Vec::new();
        for k in 0..=n {
            if k > 0 {
                assert!(live.player.step(&mut live.term).unwrap());
                assert_eq!(live.player.position(), k);
            }
            // Replayed to k on a fresh player (a rebuild).
            let mut fresh = start(&r);
            fresh.player.seek(k, &mut fresh.term).unwrap();
            clock_at(&fresh);
            let once = state(&read_once(&r, &fresh.home), d);
            clock_at(&live);
            drain(&mut followed);
            assert_eq!(state(&followed, d), once, "{}: followed read and replay differ at point {k}", r.id);
            assert_eq!((&live.term.screen, &live.term.status), (&fresh.term.screen, &fresh.term.status), "{}: terminal differs at point {k}", r.id);
            at_k.push(once);
        }
        // Back and forward again, followed by the same reader.
        for (back, fwd) in [(n / 2, n), (0, n / 3), (n.saturating_sub(1), n)] {
            live.player.seek(back, &mut live.term).unwrap();
            clock_at(&live);
            drain(&mut followed);
            assert_eq!(state(&followed, d), at_k[back], "{}: after seeking back to {back}", r.id);
            live.player.seek(fwd, &mut live.term).unwrap();
            clock_at(&live);
            drain(&mut followed);
            assert_eq!(state(&followed, d), at_k[fwd], "{}: after seeking forward to {fwd}", r.id);
        }
    }
}

fn reaction_word(r: &Reaction) -> &'static str {
    match r {
        Reaction::Moved { .. } => "moved",
        Reaction::Rule { .. } => "rule",
        Reaction::Unscripted { .. } => "unscripted",
        Reaction::Ignored { .. } => "ignored",
    }
}

/// Types a UI action as the adapter does; the reaction to the last input.
/// `f` follows the recording's record (the questions a paged dialog asks).
fn act(run: &mut Run, f: &mut Follower, d: &AgentDef, rec: &Recording, path: &PathSpec, a: &Action) -> Option<Reaction> {
    let ctx = format!("{}: path {}", rec.id, path.name);
    let key = |run: &mut Run, k: &str| run.player.input(Input::Key { name: k.to_owned() }, &mut run.term);
    match a {
        Action::Answer(target) => {
            let read = |run: &Run| {
                let st = screen_state(d, &run.term.screen).unwrap_or_else(|| panic!("{ctx}: the agent's screen is not read"));
                st.dialog().cloned().unwrap_or_else(|| panic!("{ctx}: no dialog on screen ({})", st.word()))
            };
            let dlg = read(run);
            let mut last = None;
            for step in answer_steps(&dlg, *target) {
                match step {
                    AnswerStep::MoveTo(i) => {
                        let now = read(run).selected.unwrap_or_else(|| panic!("{ctx}: no selection read"));
                        for k in arrows_for(&dlg, now, i) {
                            last = Some(key(run, k));
                        }
                        assert_eq!(read(run).selected, Some(i), "{ctx}: the selection did not reach option {}", i + 1);
                    }
                    AnswerStep::Choose | AnswerStep::Submit => last = Some(key(run, "enter")),
                    AnswerStep::MoveToSubmit => panic!("{ctx}: form dialogs are not recorded"),
                }
            }
            last
        }
        Action::Answers(choices) => {
            clock_at(run);
            drain(f);
            let questions = pages::asked_questions(f.projection()).unwrap_or_else(|| panic!("{ctx}: the record holds no questions"));
            let st = screen_state(d, &run.term.screen).unwrap_or_else(|| panic!("{ctx}: the agent's screen is not read"));
            let dlg = st.dialog().unwrap_or_else(|| panic!("{ctx}: no dialog on screen ({})", st.word()));
            assert_eq!(pages::offer(dlg, &questions), Ok(()), "{ctx}: the dialog is not answered in one action");
            assert_eq!(choices.len(), questions.len(), "{ctx}: one answer per question");
            let answers: Vec<AnswerItem> = questions
                .iter()
                .zip(choices)
                .map(|(q, c)| {
                    let (options, text) = match c {
                        Pick::One(n) => (vec![*n], None),
                        Pick::Many { options, text } => (options.clone(), text.clone()),
                    };
                    AnswerItem { question_id: q.id.clone(), option_ids: options.iter().map(|n| q.options[*n].id.clone()).collect(), text }
                })
                .collect();
            let types_text = dlg.pages.as_ref().is_some_and(|p| p.types_text);
            let mut walk = FormWalk::answer(&questions, &answers, types_text).unwrap_or_else(|e| panic!("{ctx}: {e:?}"));
            let mut last = None;
            // A screen the walk waits for: the recording plays on once (the
            // next point), then the walk gives up.
            let mut played = false;
            loop {
                let st = screen_state(d, &run.term.screen).unwrap_or(ScreenState::Unknown { why: "unread" });
                match walk.next(&st) {
                    Move::Keys(keys) => {
                        for k in keys {
                            last = Some(key(run, k));
                        }
                        run.player.settle(&mut run.term).unwrap();
                        played = false;
                    }
                    Move::Type(text) => {
                        last = Some(run.player.input(Input::Paste { text }, &mut run.term));
                        run.player.settle(&mut run.term).unwrap();
                        played = false;
                    }
                    Move::Submit(k) => break Some(key(run, k)),
                    Move::Again if !played => {
                        run.player.run(&mut run.term).unwrap();
                        played = true;
                    }
                    Move::Again | Move::Stop(..) | Move::Done => break last,
                }
            }
        }
        Action::Send(text) => {
            let input = d.input.unwrap_or_else(|| panic!("{ctx}: the agent takes no input"));
            Some(run.player.input(Input::Prompt { text: text.clone(), key: input.submit_key.to_owned() }, &mut run.term))
        }
        Action::Paste(text) => Some(run.player.input(Input::Paste { text: text.clone() }, &mut run.term)),
        Action::Key(k) => Some(key(run, k)),
        Action::Stop => {
            let input = d.input.unwrap_or_else(|| panic!("{ctx}: the agent takes no input"));
            let mut last = None;
            for _ in 0..input.stop_presses.max(1) {
                last = Some(key(run, input.stop_key));
            }
            last
        }
        Action::Run => {
            run.player.run(&mut run.term).unwrap();
            None
        }
    }
}

fn walk(rec: &std::sync::Arc<Recording>, path: &PathSpec) -> Vec<String> {
    let d = def(rec);
    let mut run = start(rec);
    let from = rec.index_of(&path.from).unwrap();
    run.player.seek(from + 1, &mut run.term).unwrap();
    let mut f = follower(rec, &run.home);
    clock_at(&run);
    drain(&mut f);
    let mut log = Vec::new();
    for (i, step) in path.steps.iter().enumerate() {
        let ctx = format!("{}: path {}: step {}", rec.id, path.name, i + 1);
        let r = act(&mut run, &mut f, d, rec, path, &step.action);
        run.player.settle(&mut run.term).unwrap();
        clock_at(&run);
        drain(&mut f);
        let st = run.player.state();
        if let Some(want) = &step.reaction {
            let got = r.as_ref().map(reaction_word).unwrap_or("none");
            assert_eq!(got, want, "{ctx}: reaction {r:?}");
        }
        if let Some(want) = &step.at {
            assert_eq!(st.at.as_deref(), Some(want.as_str()), "{ctx}: at");
        }
        if let Some(want) = step.waiting {
            assert_eq!(st.waiting, want, "{ctx}: waiting");
        }
        if let Some(want) = &step.screen {
            let got = screen_state(d, &run.term.screen).map(|s| s.word()).unwrap_or("unread");
            assert_eq!(got, want, "{ctx}: screen");
        }
        if !step.shows.is_empty() {
            // `shows` looks at whole items.
            let text = account(&f, d, "", usize::MAX).join("\n");
            for s in &step.shows {
                assert!(text.contains(s.as_str()), "{ctx}: the conversation does not show {s:?}:\n{text}");
            }
        }
        log.push(format!("step {} {:?} → {} at {}", i + 1, step.action, r.as_ref().map(reaction_word).unwrap_or("-"), st.at.as_deref().unwrap_or("-")));
    }
    log.extend(account(&f, d, "", 240));
    log
}

#[test]
fn interaction_paths_and_the_expected_conversations() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("data/expected");
    let bless = std::env::var_os("YAHUI_TESTRUN_BLESS").is_some();
    let mut stale = Vec::new();
    for r in recordings() {
        let d = def(&r);
        let mut text = vec![format!("# {}: the whole timeline ({} points)", r.id, r.timeline.len())];
        let mut run = start(&r);
        run.player.seek(r.timeline.len(), &mut run.term).unwrap();
        clock_at(&run);
        text.extend(account(&read_once(&r, &run.home), d, "", 240));
        for p in &r.paths {
            text.push(String::new());
            text.push(format!("# path {}{} (from {})", p.name, if p.off { " [off the script]" } else { "" }, p.from));
            text.extend(walk(&r, p));
        }
        let text = text.join("\n") + "\n";
        let file = dir.join(format!("{}.txt", r.id));
        if bless {
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(&file, &text).unwrap();
        } else if std::fs::read_to_string(&file).ok().as_deref() != Some(text.as_str()) {
            stale.push(file.display().to_string());
        }
    }
    assert!(stale.is_empty(), "the conversations differ from the expectation (YAHUI_TESTRUN_BLESS=1 rewrites them; review the diff):\n{}", stale.join("\n"));
}

/// Every recording reaches its cells: the catalog names a point for each
/// covered cell, and seeking there leaves the player after that point.
#[test]
fn catalog_points_are_reachable() {
    let cat = bundle::catalog();
    for a in cat["agents"].as_array().unwrap().iter().filter(|a| only(a["agent"].as_str().unwrap_or(""))) {
        for t in a["types"].as_array().unwrap() {
            let Some(rid) = t["recording"].as_str() else { continue };
            let rec = bundle::recording(rid).unwrap();
            let idx = t["index"].as_u64().unwrap() as usize;
            let mut run = start(&rec);
            run.player.seek(idx + 1, &mut run.term).unwrap();
            assert_eq!(run.player.state().at.as_deref(), t["point"].as_str(), "{}", t["id"]);
        }
    }
}

/// In the Test Run window the recording plays now (the player's live
/// clock): Codex's usage limit holds after the point that reaches it, and
/// resets as long after that point as recorded. A reader judges the reset
/// against the wall clock, so with the recorded clock (long past) it would
/// clear at once.
#[test]
fn a_recorded_usage_limit_holds_in_the_window() {
    if !only("codex") {
        return;
    }
    let rec = bundle::recording("codex").unwrap();
    let at = rec.index_of("lim-fail").unwrap();
    let mut run = start(&rec);
    run.player.set_live_clock(true);
    let now = || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64;
    let before = now();
    run.player.seek(at + 1, &mut run.term).unwrap();
    let after = now();
    let f = read_once(&rec, &run.home);
    let limit = f.projection().facts().limit.clone().expect("the usage limit holds");
    let resets = agents::unix_ms_from_rfc3339(limit.resets_at.as_deref().unwrap()).unwrap();
    // As recorded: the record at the start plus the gaps up to the point, and the window's reset.
    let reached = yahui_testrun::clock::parse(&rec.start).unwrap() + rec.timeline[..=at].iter().map(|n| n.gap_ms.unwrap_or(yahui_testrun::player::DEFAULT_GAP_MS) as i64).sum::<i64>();
    let recorded_reset = rec.timeline[at].records.iter().find_map(|r| r.pointer("/payload/rate_limits/primary/resets_at").and_then(Value::as_i64)).expect("the used-up window") * 1000;
    let ahead = recorded_reset - reached;
    assert!(ahead > 0);
    assert!((before + ahead - 1000..=after + ahead).contains(&resets), "resets {resets}, expected {} ..= {}", before + ahead, after + ahead);
}

/// The tests read on the recording's own clock (`clock_at`): Claude Code's
/// wakeup and cron keep their times after the points that set them (the
/// wakeup until it fires), and its usage limit holds after the point that
/// reaches it, with its window and reset time. Read on the wall clock, days
/// later, all were past at once.
#[test]
fn claude_times_are_judged_on_the_recorded_clock() {
    if !only("claude") {
        return;
    }
    let rec = bundle::recording("claude").unwrap();
    let mut run = start(&rec);
    let schedules = |run: &Run| {
        clock_at(run);
        let f = read_once(&rec, &run.home);
        f.projection().facts().schedules.iter().map(|x| (x.kind.as_str().to_owned(), x.next_at.clone())).collect::<Vec<_>>()
    };
    let cron = ("cron".to_owned(), Some("2026-11-23T09:00:00.000Z".to_owned()));
    run.player.seek(rec.index_of("cron").unwrap() + 1, &mut run.term).unwrap();
    let s = schedules(&run);
    assert_eq!(s.len(), 2, "{s:?}");
    assert!(s[0].0 == "wakeup" && s[0].1.is_some(), "the wakeup is pending: {s:?}");
    assert_eq!(s[1], cron, "the cron's next time");
    run.player.seek(rec.index_of("wakeup-fire").unwrap() + 1, &mut run.term).unwrap();
    assert_eq!(schedules(&run), [cron], "the wakeup fired");
    run.player.seek(rec.index_of("limit").unwrap() + 1, &mut run.term).unwrap();
    clock_at(&run);
    let f = read_once(&rec, &run.home);
    let l = f.projection().facts().limit.clone().expect("the usage limit holds");
    assert_eq!((l.window.as_deref(), l.resets_at.as_deref()), (Some("five_hour"), Some("2026-11-20T15:00:00Z")));
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64
}

/// The pointers of the times `v` holds (epoch seconds or milliseconds of
/// this century's first half, RFC 3339 strings).
fn time_pointers(v: &Value, at: &str, out: &mut Vec<String>) {
    match v {
        Value::Object(m) => {
            for (k, x) in m {
                time_pointers(x, &format!("{at}/{}", k.replace('~', "~0").replace('/', "~1")), out);
            }
        }
        Value::Array(a) => {
            for (i, x) in a.iter().enumerate() {
                time_pointers(x, &format!("{at}/{i}"), out);
            }
        }
        Value::Number(n) => {
            let t = n.as_i64().unwrap_or(0);
            if (1_600_000_000..2_100_000_000).contains(&t) || (1_600_000_000_000..2_100_000_000_000).contains(&t) {
                out.push(at.to_owned());
            }
        }
        Value::String(s) if yahui_testrun::clock::parse(s).is_some() => out.push(at.to_owned()),
        _ => {}
    }
}

/// Every time a record holds moves with the clock in the window: it is the
/// file's clock field or one of its `times` (`db.times` for opencode's
/// rows). Readers judge times against the wall clock (how long a turn has
/// run, when a usage limit resets), so a time left as recorded is days off
/// there: opencode's waiting turn read "Working for 88h". Raw lines are
/// written as they are.
#[test]
fn every_recorded_time_moves_with_the_clock() {
    let mut stay = BTreeSet::new();
    for rec in recordings() {
        let db_times = rec.db.as_ref().map(|d| d.times.clone()).unwrap_or_default();
        for n in rec.timeline.iter().chain(rec.nodes.values()) {
            let files = std::iter::once(("main", &n.records)).chain(n.write.iter().map(|w| (w.file.as_str(), &w.records)));
            for (file, records) in files.filter(|(_, r)| !r.is_empty()) {
                let spec = rec.files.get(file).unwrap_or_else(|| panic!("{} {}: no file {file}", rec.id, n.id));
                let clock = spec.clock.as_ref().map(|c| format!("/{}", c.field));
                for r in records.iter().filter(|r| r.is_object()) {
                    let mut found = Vec::new();
                    time_pointers(r, "", &mut found);
                    for p in found.into_iter().filter(|p| Some(p) != clock.as_ref() && !spec.times.contains(p)) {
                        stay.insert(format!("{} file {file}: {p}", rec.id));
                    }
                }
            }
            for o in &n.sql {
                let mut found = Vec::new();
                time_pointers(o, "", &mut found);
                for p in found.into_iter().filter(|p| !db_times.contains(p)) {
                    stay.insert(format!("{} db: {p}", rec.id));
                }
            }
        }
    }
    assert!(stay.is_empty(), "times that stay as recorded in the window:\n{}", stay.into_iter().collect::<Vec<_>>().join("\n"));
}

/// opencode's rows hold their times in its database: in the window the
/// turn waiting at the first permission request started now, as the point
/// sought does.
#[test]
fn opencode_rows_play_now() {
    if !only("opencode") {
        return;
    }
    let rec = bundle::recording("opencode").unwrap();
    let at = rec.index_of("perm1").unwrap();
    let mut run = start(&rec);
    run.player.set_live_clock(true);
    let before = now_ms();
    run.player.seek(at + 1, &mut run.term).unwrap();
    let after = now_ms();
    let db = rusqlite::Connection::open(run.home.join(&rec.db.as_ref().unwrap().path)).unwrap();
    let (created, data): (i64, String) =
        db.query_row("select time_created, data from session_message where id = 'msg_a08'", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    assert!((before..=after).contains(&created), "the turn started at {created}, not in {before}..={after}");
    let data: Value = serde_json::from_str(&data).unwrap();
    assert_eq!(data["time"]["created"].as_i64(), Some(created));
}
