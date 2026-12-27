//! Terminal views against a real Herdr (official v0.9.5): `yahui-gateway
//! source --backend herdr` through the bridge, driven with yahui-protocol
//! messages; frames decoded with `vt100`.
//!
//! Run with `HERDR_BIN=/path/to/herdr cargo test -p yahui-backend-herdr --
//! --include-ignored`.

mod common;

use base64::Engine as _;
use common::*;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// One terminal's latest decoded frame.
#[derive(Debug, Clone)]
struct Screen {
    cols: u16,
    rows: u16,
    lines: Vec<String>,
    alternate: bool,
    frames: usize,
}

/// A view as a client tracks it.
#[derive(Debug)]
struct View {
    view_id: String,
    epoch: String,
    mode: String,
    tab: Option<String>,
    sequence: u64,
    next_seq: u64,
    /// Members in view order with their geometry.
    members: Vec<(String, Option<u16>, Option<u16>)>,
    screens: HashMap<String, Screen>,
    connected: bool,
    resets: usize,
    closed: Option<String>,
}

impl View {
    fn terms(&self) -> Vec<String> {
        self.members.iter().map(|m| m.0.clone()).collect()
    }

    fn lines(&self, term: &str) -> Vec<String> {
        self.screens
            .get(term)
            .map(|s| s.lines.clone())
            .unwrap_or_default()
    }

    fn dump(&self) -> String {
        let mut out = format!(
            "view {} connected={} closed={:?} members={:?}\n",
            self.view_id, self.connected, self.closed, self.members
        );
        for (t, s) in &self.screens {
            out += &format!(
                "--- {t} {}x{} ({} frames)\n{}\n",
                s.cols,
                s.rows,
                s.frames,
                s.lines.join("\n")
            );
        }
        out
    }

    fn apply(&mut self, p: &Value) {
        let seq: u64 = p["sequence"].as_str().unwrap().parse().unwrap();
        assert_eq!(seq, self.sequence + 1, "sequence must increase by one: {p}");
        self.sequence = seq;
        let epoch = p["source_epoch"].as_str().unwrap();
        if epoch != self.epoch {
            assert_eq!(p["reset"], true, "a new epoch comes with reset");
            self.epoch = epoch.to_owned();
        }
        if p["reset"] == true {
            self.resets += 1;
            self.screens.clear();
        }
        for e in p["events"].as_array().unwrap() {
            match e["type"].as_str().unwrap() {
                "view" => {
                    self.tab = e["tab_id"].as_str().map(str::to_owned);
                    self.members = e["terminals"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|t| {
                            (
                                t["terminal_id"].as_str().unwrap().to_owned(),
                                t["cols"].as_u64().map(|c| c as u16),
                                t["rows"].as_u64().map(|c| c as u16),
                            )
                        })
                        .collect();
                    let keep: Vec<String> = self.terms();
                    self.screens.retain(|t, _| keep.contains(t));
                }
                "state" => self.connected = e["connected"] == true,
                "output" => {
                    assert_eq!(e["kind"], "full", "herdr views are rendered: {e}");
                    let t = e["terminal_id"].as_str().unwrap().to_owned();
                    assert!(
                        self.terms().contains(&t),
                        "frame of {t}, not a member {:?}",
                        self.members
                    );
                    let cols = e["cols"].as_u64().unwrap() as u16;
                    let rows = e["rows"].as_u64().unwrap() as u16;
                    let data = base64::engine::general_purpose::STANDARD
                        .decode(e["data"].as_str().unwrap())
                        .unwrap();
                    let mut parser = vt100::Parser::new(rows, cols, 0);
                    parser.process(&data);
                    let lines = parser
                        .screen()
                        .rows(0, cols)
                        .map(|r| r.trim_end().to_owned())
                        .collect();
                    let frames = self.screens.get(&t).map_or(0, |s| s.frames) + 1;
                    self.screens.insert(
                        t,
                        Screen {
                            cols,
                            rows,
                            lines,
                            alternate: e["alternate_screen"] == true,
                            frames,
                        },
                    );
                }
                "error" => {
                    self.closed = Some(e["code"].as_str().unwrap_or("?").to_owned());
                }
                _ => {}
            }
        }
        if p["closed"] == true && self.closed.is_none() {
            self.closed = Some("closed".into());
        }
    }
}

fn open(c: &mut Client, m: &Mirror, target: Value, cols: u16, rows: u16) -> Result<View, Value> {
    let mut p = json!({
        "machine_id": m.machine,
        "runtime_epoch": m.runtime().epoch,
        "cols": cols,
        "rows": rows,
        "theme": {"appearance": "light", "foreground": "#24292f", "background": "#ffffff"},
    });
    for (k, v) in target.as_object().unwrap() {
        p[k] = v.clone();
    }
    let r = c.call("terminal.view.open", p);
    if let Some(e) = r.get("error") {
        return Err(e.clone());
    }
    let r = &r["result"];
    Ok(View {
        view_id: s(&r["view_id"]),
        epoch: s(&r["source_epoch"]),
        mode: s(&r["mode"]),
        tab: r["tab_id"].as_str().map(str::to_owned),
        sequence: 0,
        next_seq: 1,
        members: Vec::new(),
        screens: HashMap::new(),
        connected: false,
        resets: 0,
        closed: None,
    })
}

/// Applies the next event of `v`; false on timeout.
fn pump(c: &mut Client, v: &mut View, timeout: Duration) -> bool {
    let view_id = v.view_id.clone();
    match c.try_notification_where(timeout, |n| {
        n["method"] == "terminal.view.event" && n["params"]["view_id"] == view_id.as_str()
    }) {
        Some(n) => {
            v.apply(&n["params"]);
            true
        }
        None => false,
    }
}

fn wait(c: &mut Client, v: &mut View, what: &str, pred: impl Fn(&View) -> bool) {
    let deadline = Instant::now() + TIMEOUT;
    while !pred(v) {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() || !pump(c, v, left) {
            panic!("timed out waiting for {what}\n{}", v.dump());
        }
    }
}

/// Applies every event that is already there or arrives within `quiet`.
fn drain(c: &mut Client, v: &mut View, quiet: Duration) {
    while pump(c, v, quiet) {}
}

fn send(c: &mut Client, v: &mut View, term: Option<&str>, input: Value) -> Value {
    let mut p = json!({
        "view_id": v.view_id,
        "seq": v.next_seq.to_string(),
        "source_epoch": v.epoch,
        "input": input,
    });
    if let Some(t) = term {
        p["terminal_id"] = json!(t);
    }
    let r = c.call("terminal.view.send", p);
    if r.get("result").is_some() {
        assert_eq!(r["result"]["state"], "forwarded");
        v.next_seq += 1;
    }
    r
}

fn key(k: &str) -> Value {
    json!({"kind": "key", "key": k, "modifiers": 0, "phase": "press"})
}

fn char_key(ch: char) -> Value {
    let shift = if ch.is_uppercase() { 1 } else { 0 };
    json!({"kind": "key", "key": ch.to_string(), "modifiers": shift, "phase": "press",
           "generated_text": ch.to_string()})
}

/// Types `text` as semantic key presses (`\n` = Enter, `\x1b` = Esc).
fn type_text(c: &mut Client, v: &mut View, term: &str, text: &str) {
    let events: Vec<Value> = text
        .chars()
        .map(|ch| match ch {
            '\n' => key("Enter"),
            '\x1b' => key("Esc"),
            ch => char_key(ch),
        })
        .collect();
    for batch in events.chunks(64) {
        let r = send(
            c,
            v,
            Some(term),
            json!({"type": "semantic", "events": batch}),
        );
        assert!(r.get("result").is_some(), "send failed: {r}");
    }
}

fn has_line(v: &View, term: &str, text: &str) -> bool {
    v.lines(term).iter().any(|l| l == text)
}

fn prompt(v: &View, term: &str) -> bool {
    v.lines(term).iter().any(|l| l.starts_with('$'))
}

/// `(rows, cols)` printed by the last command line ending in `stty size`:
/// the first line after it that is two numbers.
fn stty_size(lines: &[String]) -> Option<(u16, u16)> {
    let row = lines.iter().rposition(|l| l.ends_with("stty size"))?;
    lines[row + 1..].iter().find_map(|l| {
        let mut parts = l.split_whitespace();
        let rows = parts.next()?.parse().ok()?;
        let cols = parts.next()?.parse().ok()?;
        parts.next().is_none().then_some((rows, cols))
    })
}

/// A Herdr + gateway + client with the herdr runtime live.
fn setup(h: &Herdr) -> (Gateway, Client, Mirror) {
    let gw = Gateway::new(h);
    let (mut c, mut m) = connect(&gw);
    m.until(&mut c, "live runtime", |st| {
        st.runtimes()
            .any(|r| r.freshness == yahui_protocol::catalog::Freshness::Live)
    });
    (gw, c, m)
}

/// `workspace.create` through Yahui; returns (workspace, tab, terminal) once
/// the catalog has them.
fn workspace(c: &mut Client, m: &mut Mirror, h: &Herdr, label: &str) -> (String, String, String) {
    let r = run(
        c,
        m,
        "workspace.create",
        json!({"folder": h.work(), "label": label}),
    );
    let (ws, tab, term) = (s(&r["workspace_id"]), s(&r["tab_id"]), s(&r["terminal_id"]));
    let t2 = term.clone();
    m.until(c, "the new terminal", move |st| st.terminal(&t2).is_some());
    (ws, tab, term)
}

/// Connections Herdr has accepted on its ClientShell socket (from the
/// kernel's socket table).
#[cfg(target_os = "linux")]
fn client_connections(h: &Herdr) -> usize {
    let path = h.api_socket().with_file_name("herdr-client.sock");
    let path = path.to_str().unwrap();
    std::fs::read_to_string("/proc/net/unix")
        .unwrap()
        .lines()
        .skip(1)
        .filter(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            f.len() >= 8 && f[7] == path && f[5] == "03"
        })
        .count()
}

/// The same on macOS (no /proc): the Unix sockets the server process holds
/// that are named after the ClientShell socket (`lsof -U`; an accepted
/// connection carries its listener's name), minus the listener itself.
/// Counted by socket (`lsof`'s device field), not by descriptor: one socket
/// may be open on several descriptors.
#[cfg(not(target_os = "linux"))]
fn client_connections(h: &Herdr) -> usize {
    let path = h.api_socket().with_file_name("herdr-client.sock");
    let pid = h.server_pid().to_string();
    let out = std::process::Command::new("lsof")
        .args(["-a", "-U", "-p", &pid, "-F", "dn"])
        .output()
        .expect("run lsof");
    let mut sockets = std::collections::BTreeSet::new();
    let mut device = "";
    let text = String::from_utf8_lossy(&out.stdout);
    for l in text.lines() {
        if let Some(d) = l.strip_prefix('d') {
            device = d;
        } else if let Some(n) = l.strip_prefix('n') {
            if std::path::Path::new(n) == path.as_path() {
                sockets.insert(device.to_owned());
            }
        }
    }
    sockets.len().saturating_sub(1)
}

/// Herdr's structure (workspace, tab, pane IDs).
fn structure(h: &Herdr) -> Vec<String> {
    let s = h.snapshot();
    let mut v = Vec::new();
    for (k, id) in [
        ("workspaces", "workspace_id"),
        ("tabs", "tab_id"),
        ("panes", "pane_id"),
    ] {
        for x in s[k].as_array().unwrap() {
            v.push(format!("{k}:{}", x[id].as_str().unwrap()));
        }
    }
    v.sort();
    v
}

/// The PTY size `(rows, cols)` of the shell in Herdr pane `pane` (native).
fn pty_size(h: &Herdr, pane: &str) -> Option<(u16, u16)> {
    let r = h.call("pane.process_info", json!({"pane_id": pane})).ok()?;
    let pid = r["process_info"]["shell_pid"].as_u64()?;
    let tty = std::fs::File::open(tty_of(pid as u32)?).ok()?;
    let out = std::process::Command::new("stty")
        .arg("size")
        .stdin(tty)
        .output()
        .ok()?;
    let text = String::from_utf8(out.stdout).ok()?;
    let mut parts = text.split_whitespace();
    Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
}

/// Native pane IDs of a Herdr workspace (by label), in Herdr's order.
fn native_panes(h: &Herdr, ws_label: &str) -> Vec<String> {
    let snap = h.snapshot();
    let ws = snap["workspaces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["label"] == ws_label)
        .unwrap()["workspace_id"]
        .clone();
    snap["panes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| p["workspace_id"] == ws)
        .map(|p| s(&p["pane_id"]))
        .collect()
}

#[test]
#[ignore = "set HERDR_BIN to a herdr v0.9.5 binary to run"]
fn shell_commands_render_and_views_create_nothing() {
    let h = Herdr::started();
    for name in ["alpha.txt", "beta.txt", "gamma.md"] {
        std::fs::write(h.work().join(name), "").unwrap();
    }
    std::fs::write(h.work().join("known.txt"), "line one\nline two\n").unwrap();
    let (_gw, mut c, mut m) = setup(&h);
    let (_ws, tab, term) = workspace(&mut c, &mut m, &h, "simple");
    let before = structure(&h);
    // The source's own inactive boot-evidence connection (opened once Herdr
    // has a workspace) is the only one before any view.
    let conns = wait_for("the boot-evidence connection", || {
        let n = client_connections(&h);
        (n == 1).then_some(n)
    });

    let mut v = open(&mut c, &m, json!({"tab_id": tab}), 100, 30).unwrap();
    assert_eq!(v.mode, "rendered");
    assert_eq!(v.tab.as_deref(), Some(tab.as_str()));
    wait(&mut c, &mut v, "prompt", |v| prompt(v, &term));
    assert!(v.connected);
    assert_eq!(v.terms(), vec![term.clone()]);
    // One more native connection, nothing created in Herdr.
    assert_eq!(client_connections(&h), conns + 1);
    assert_eq!(structure(&h), before);

    type_text(&mut c, &mut v, &term, "echo hello-yahui\n");
    wait(&mut c, &mut v, "echo output", |v| {
        has_line(v, &term, "hello-yahui")
    });
    let l = v.lines(&term);
    let cmd = l
        .iter()
        .position(|l| l.ends_with("echo hello-yahui"))
        .unwrap();
    assert_eq!(l[cmd + 1], "hello-yahui");

    type_text(&mut c, &mut v, &term, "ls\n");
    wait(&mut c, &mut v, "ls output", |v| {
        v.lines(&term)
            .iter()
            .any(|l| l.contains("alpha.txt") && l.contains("beta.txt") && l.contains("gamma.md"))
    });
    type_text(&mut c, &mut v, &term, "cat known.txt\n");
    wait(&mut c, &mut v, "cat output", |v| {
        has_line(v, &term, "line two")
    });
    let l = v.lines(&term);
    let one = l.iter().position(|l| l == "line one").unwrap();
    assert_eq!(l[one + 1], "line two");
    assert!(l[one - 1].ends_with("cat known.txt"));

    // A second view of the same tab is a second native connection; closing
    // both releases them; nothing was created.
    let mut v2 = open(&mut c, &m, json!({"terminal_id": term}), 90, 25).unwrap();
    wait(&mut c, &mut v2, "second view", |v| prompt(v, &term));
    assert_eq!(client_connections(&h), conns + 2);
    for s in [&v.view_id, &v2.view_id] {
        assert_eq!(
            c.ok("terminal.view.close", json!({"view_id": s})),
            json!({"closed": true})
        );
    }
    wait_for("native connections released", || {
        (client_connections(&h) == conns).then_some(())
    });
    assert_eq!(structure(&h), before);
    // Closing a view does not close the pane.
    assert!(h.snapshot()["panes"].as_array().unwrap().len() == 1);
}

#[test]
#[ignore = "set HERDR_BIN to a herdr v0.9.5 binary to run"]
fn vim_edits_a_file_through_semantic_keys() {
    let h = Herdr::started();
    let file = h.work().join("edit.txt");
    std::fs::write(&file, "first line\nsecond line\n").unwrap();
    let (_gw, mut c, mut m) = setup(&h);
    let (_ws, tab, term) = workspace(&mut c, &mut m, &h, "vim");
    let mut v = open(&mut c, &m, json!({"tab_id": tab}), 100, 30).unwrap();
    wait(&mut c, &mut v, "prompt", |v| prompt(v, &term));

    // A status-line marker that vim redraws (not the transient file message).
    type_text(
        &mut c,
        &mut v,
        &term,
        "vim -u NONE -N -n -c 'set laststatus=2 statusline=YAHUI-VIM-%f' edit.txt\n",
    );
    wait(&mut c, &mut v, "vim screen", |v| {
        let l = v.lines(&term);
        l.first().map(String::as_str) == Some("first line")
            && l.get(1).map(String::as_str) == Some("second line")
            && l.iter().any(|x| x.starts_with("YAHUI-VIM-edit.txt"))
    });
    assert!(v.screens[&term].alternate, "vim uses the alternate screen");
    let r = send(
        &mut c,
        &mut v,
        Some(&term),
        json!({"type": "semantic", "events": [key("Down")]}),
    );
    assert!(r.get("result").is_some(), "{r}");
    type_text(&mut c, &mut v, &term, "A appended XYZ");
    wait(&mut c, &mut v, "typed text", |v| {
        v.lines(&term).get(1).map(String::as_str) == Some("second line appended XYZ")
    });
    // Ctrl-W deletes the last word.
    let r = send(
        &mut c,
        &mut v,
        Some(&term),
        json!({"type": "semantic", "events": [{"kind": "key", "key": "w", "modifiers": 2, "phase": "press"}]}),
    );
    assert!(r.get("result").is_some(), "{r}");
    wait(&mut c, &mut v, "ctrl-w", |v| {
        v.lines(&term).get(1).map(String::as_str) == Some("second line appended")
    });
    type_text(&mut c, &mut v, &term, "\x1b:wq\n");
    wait(&mut c, &mut v, "vim exited", |v| {
        v.screens.get(&term).is_some_and(|s| !s.alternate)
    });
    wait_for("file written", || {
        let text = std::fs::read_to_string(&file).ok()?;
        (text == "first line\nsecond line appended \n").then_some(())
    });
}

#[test]
#[ignore = "set HERDR_BIN to a herdr v0.9.5 binary to run"]
fn resize_changes_frames_and_pty_size() {
    let h = Herdr::started();
    let (_gw, mut c, mut m) = setup(&h);
    let (_ws, tab, term) = workspace(&mut c, &mut m, &h, "resize");
    let mut v = open(&mut c, &m, json!({"tab_id": tab}), 100, 30).unwrap();
    wait(&mut c, &mut v, "prompt", |v| prompt(v, &term));
    let s0 = v.screens[&term].clone();
    assert_eq!(s0.rows, 30);
    assert_eq!(v.members[0].1, Some(s0.cols));

    type_text(&mut c, &mut v, &term, "stty size\n");
    wait(&mut c, &mut v, "stty 1", |v| {
        stty_size(&v.lines(&term)).is_some()
    });
    assert_eq!(
        stty_size(&v.lines(&term)),
        Some((s0.rows, s0.cols)),
        "PTY = pane content"
    );

    let r = send(
        &mut c,
        &mut v,
        None,
        json!({"type": "resize", "cols": 120, "rows": 40}),
    );
    assert!(r.get("result").is_some(), "{r}");
    wait(&mut c, &mut v, "resized frame", |v| {
        v.screens.get(&term).is_some_and(|s| s.rows == 40)
    });
    let s1 = v.screens[&term].clone();
    assert!(s1.cols > s0.cols);
    // Membership reports the new geometry too.
    wait(&mut c, &mut v, "membership geometry", |v| {
        v.members[0].2 == Some(40)
    });
    type_text(&mut c, &mut v, &term, "stty size\n");
    wait(&mut c, &mut v, "stty 2", |v| {
        stty_size(&v.lines(&term)) == Some((40, s1.cols))
    });

    let r = send(
        &mut c,
        &mut v,
        None,
        json!({"type": "resize", "cols": 60, "rows": 20}),
    );
    assert!(r.get("result").is_some(), "{r}");
    wait(&mut c, &mut v, "small frame", |v| {
        v.screens.get(&term).is_some_and(|s| s.rows == 20)
    });
    let s2 = v.screens[&term].clone();
    type_text(&mut c, &mut v, &term, "stty size\n");
    wait(&mut c, &mut v, "stty 3", |v| {
        stty_size(&v.lines(&term)) == Some((20, s2.cols))
    });
}

#[test]
#[ignore = "set HERDR_BIN to a herdr v0.9.5 binary to run"]
fn panes_have_their_own_frames_and_membership_follows_splits() {
    let h = Herdr::started();
    let (_gw, mut c, mut m) = setup(&h);
    let (_ws, tab, left) = workspace(&mut c, &mut m, &h, "split");
    let left_pane = m.panes_of_tab(&tab)[0].clone();
    let r = run(
        &mut c,
        &m,
        "pane.split",
        json!({"pane_id": left_pane, "direction": "right", "terminal": {}}),
    );
    let right = s(&r["terminal_id"]);
    let r2 = right.clone();
    m.until(&mut c, "right terminal", move |st| {
        st.terminal(&r2).is_some()
    });

    let mut v = open(&mut c, &m, json!({"tab_id": tab}), 100, 30).unwrap();
    wait(&mut c, &mut v, "both prompts", |v| {
        prompt(v, &left) && prompt(v, &right)
    });
    assert_eq!(v.terms(), vec![left.clone(), right.clone()]);
    type_text(&mut c, &mut v, &left, "echo LEFT-ONLY\n");
    type_text(&mut c, &mut v, &right, "echo RIGHT-ONLY\n");
    wait(&mut c, &mut v, "both outputs", |v| {
        has_line(v, &left, "LEFT-ONLY") && has_line(v, &right, "RIGHT-ONLY")
    });
    let lt = v.lines(&left).join("\n");
    let rt = v.lines(&right).join("\n");
    assert!(!lt.contains("RIGHT-ONLY"), "{lt}");
    assert!(!rt.contains("LEFT-ONLY"), "{rt}");
    let (ls, rs) = (v.screens[&left].clone(), v.screens[&right].clone());
    assert!(ls.cols + rs.cols < 100, "a border between the panes");
    assert_eq!(ls.rows, rs.rows);

    // A terminal view of one pane shows only that terminal.
    let mut only = open(&mut c, &m, json!({"terminal_id": right}), 100, 30).unwrap();
    wait(&mut c, &mut only, "filtered view", |v| prompt(v, &right));
    assert_eq!(only.terms(), vec![right.clone()]);
    assert_eq!(only.tab.as_deref(), Some(tab.as_str()));
    c.ok("terminal.view.close", json!({"view_id": only.view_id}));

    // Split while viewing: a membership event and frames of the new terminal.
    let right_pane = m
        .state
        .panes_of_terminal(&right)
        .first()
        .unwrap()
        .id
        .to_string();
    let r = run(
        &mut c,
        &m,
        "pane.split",
        json!({"pane_id": right_pane, "direction": "down", "terminal": {}}),
    );
    let third = s(&r["terminal_id"]);
    let third_pane = s(&r["pane_id"]);
    wait(&mut c, &mut v, "third terminal in the view", |v| {
        v.terms().contains(&third) && prompt(v, &third)
    });
    assert_eq!(v.terms().len(), 3);
    // Input goes to the new terminal right away; the catalog publishes the
    // same public ID.
    type_text(&mut c, &mut v, &third, "echo THIRD\n");
    wait(&mut c, &mut v, "third output", |v| {
        has_line(v, &third, "THIRD")
    });
    let t3 = third.clone();
    m.until(&mut c, "third terminal in the catalog", move |st| {
        st.terminal(&t3).is_some()
    });

    // Close a pane while viewing: membership update; input to it is refused.
    run(
        &mut c,
        &m,
        "pane.close",
        json!({"pane_id": third_pane, "terminal": "end"}),
    );
    wait(&mut c, &mut v, "membership without the closed pane", |v| {
        v.terms() == vec![left.clone(), right.clone()]
    });
    let r = send(
        &mut c,
        &mut v,
        Some(&third),
        json!({"type": "semantic", "events": [key("Enter")]}),
    );
    assert_eq!(r["error"]["data"]["code"], "target_stale", "{r}");

    // Closing the tab closes the view with a reason.
    let ws = m.state.tab(&tab).unwrap().workspace_id.to_string();
    let r = run(
        &mut c,
        &m,
        "tab.create",
        json!({"workspace_id": ws, "label": "other"}),
    );
    let _ = r;
    run(
        &mut c,
        &m,
        "tab.close",
        json!({"tab_id": tab, "terminals": "end"}),
    );
    wait(&mut c, &mut v, "view closed", |v| v.closed.is_some());
    assert_eq!(v.closed.as_deref(), Some("target_gone"));
}

#[test]
#[ignore = "set HERDR_BIN to a herdr v0.9.5 binary to run"]
fn two_clients_different_tabs_then_the_same_tab() {
    let h = Herdr::started();
    let (gw, mut a, mut m) = setup(&h);
    let (ws, tab1, t1) = workspace(&mut a, &mut m, &h, "two");
    let r = run(
        &mut a,
        &m,
        "tab.create",
        json!({"workspace_id": ws, "label": "second"}),
    );
    let (tab2, t2) = (s(&r["tab_id"]), s(&r["terminal_id"]));
    let t2c = t2.clone();
    m.until(&mut a, "second tab", move |st| st.terminal(&t2c).is_some());
    let (mut b, mb) = connect(&gw);

    // Different tabs: each client gets its own tab's frames and types.
    let mut va = open(&mut a, &m, json!({"tab_id": tab1}), 100, 30).unwrap();
    let mut vb = open(&mut b, &mb, json!({"tab_id": tab2}), 80, 24).unwrap();
    wait(&mut a, &mut va, "A prompt", |v| prompt(v, &t1));
    wait(&mut b, &mut vb, "B prompt", |v| prompt(v, &t2));
    assert_eq!(va.terms(), vec![t1.clone()]);
    assert_eq!(vb.terms(), vec![t2.clone()]);
    type_text(&mut a, &mut va, &t1, "echo AAA-marker; stty size\n");
    type_text(&mut b, &mut vb, &t2, "echo BBB-marker; stty size\n");
    wait(&mut a, &mut va, "A output", |v| {
        has_line(v, &t1, "AAA-marker") && stty_size(&v.lines(&t1)).is_some()
    });
    wait(&mut b, &mut vb, "B output", |v| {
        has_line(v, &t2, "BBB-marker") && stty_size(&v.lines(&t2)).is_some()
    });
    // Each tab's PTY follows the client viewing it.
    let sa = va.screens[&t1].clone();
    let sb = vb.screens[&t2].clone();
    assert_eq!((sa.rows, sb.rows), (30, 24));
    assert_eq!(stty_size(&va.lines(&t1)), Some((sa.rows, sa.cols)));
    assert_eq!(stty_size(&vb.lines(&t2)), Some((sb.rows, sb.cols)));
    assert!(!vb.screens.contains_key(&t1) && !va.screens.contains_key(&t2));
    b.ok("terminal.view.close", json!({"view_id": vb.view_id}));

    // The same tab at different sizes (architecture §11.3 table): opening the
    // view makes B the tab's controller; A keeps receiving frames at its own
    // size; input claims control back; when the controller leaves, the
    // remaining viewer takes over.
    // Herdr's pane of tab 1 (the tab of workspace "two" not labelled "second").
    let snap = h.snapshot();
    let two = native_panes(&h, "two");
    let pane1 = snap["panes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|x| two.iter().any(|p| x["pane_id"] == p.as_str()))
        .find(|x| {
            snap["tabs"]
                .as_array()
                .unwrap()
                .iter()
                .any(|t| t["tab_id"] == x["tab_id"] && t["label"] != "second")
        })
        .map(|x| s(&x["pane_id"]))
        .unwrap();
    let a_size = (sa.rows, sa.cols);
    wait_for("A controls", || {
        (pty_size(&h, &pane1) == Some(a_size)).then_some(())
    });
    let mut vb = open(&mut b, &mb, json!({"tab_id": tab1}), 80, 24).unwrap();
    wait(&mut b, &mut vb, "B sees tab 1", |v| {
        v.screens.contains_key(&t1)
    });
    let b_size = {
        let s = &vb.screens[&t1];
        (s.rows, s.cols)
    };
    assert_eq!(b_size.0, 24);
    wait_for("B controls after opening", || {
        (pty_size(&h, &pane1) == Some(b_size)).then_some(())
    });
    // A still gets frames at its own size.
    type_text(&mut b, &mut vb, &t1, "echo FROM-B\n");
    wait(&mut a, &mut va, "A sees B's input", |v| {
        has_line(v, &t1, "FROM-B")
    });
    assert_eq!(va.screens[&t1].rows, 30);
    wait(&mut b, &mut vb, "B sees its input", |v| {
        has_line(v, &t1, "FROM-B")
    });
    // A types: A controls again.
    type_text(&mut a, &mut va, &t1, "echo FROM-A\n");
    wait_for("A controls after input", || {
        (pty_size(&h, &pane1) == Some(a_size)).then_some(())
    });
    wait(&mut b, &mut vb, "B sees A's input", |v| {
        has_line(v, &t1, "FROM-A")
    });
    // A closes its view: B takes over.
    a.ok("terminal.view.close", json!({"view_id": va.view_id}));
    wait_for("B controls after A left", || {
        (pty_size(&h, &pane1) == Some(b_size)).then_some(())
    });
}

#[test]
#[ignore = "set HERDR_BIN to a herdr v0.9.5 binary to run"]
fn herdr_restart_resets_the_view_without_replaying_input() {
    let mut h = Herdr::started();
    let (_gw, mut c, mut m) = setup(&h);
    let (_ws, tab, term) = workspace(&mut c, &mut m, &h, "restart");
    let mut v = open(&mut c, &m, json!({"tab_id": tab}), 100, 30).unwrap();
    wait(&mut c, &mut v, "prompt", |v| prompt(v, &term));
    type_text(&mut c, &mut v, &term, "echo before-restart\n");
    wait(&mut c, &mut v, "before", |v| {
        has_line(v, &term, "before-restart")
    });
    let epoch0 = v.epoch.clone();
    let resets0 = v.resets;

    h.stop();
    wait(&mut c, &mut v, "disconnected", |v| !v.connected);
    assert!(v.resets > resets0 && v.epoch != epoch0);
    // Input while disconnected is refused, not queued.
    let r = send(
        &mut c,
        &mut v,
        Some(&term),
        json!({"type": "semantic", "events": [{"kind": "text", "text": "echo NEVER-REPLAYED"}, key("Enter")]}),
    );
    assert!(
        matches!(
            r["error"]["data"]["code"].as_str(),
            Some("native_not_ready" | "target_stale")
        ),
        "{r}"
    );

    h.start();
    // The tab survives Herdr's restore: a full frame under a new epoch,
    // with the restored (new) terminal.
    wait(&mut c, &mut v, "reconnected with a frame", |v| {
        v.connected && v.closed.is_none() && v.members.len() == 1 && {
            let t = &v.members[0].0;
            v.screens.contains_key(t) && prompt(v, t)
        }
    });
    let t_new = v.members[0].0.clone();
    assert_ne!(t_new, term, "herdr gives restored panes new terminals");
    assert_eq!(v.tab.as_deref(), Some(tab.as_str()));
    type_text(&mut c, &mut v, &t_new, "echo after-restart\n");
    wait(&mut c, &mut v, "after", |v| {
        has_line(v, &t_new, "after-restart")
    });
    drain(&mut c, &mut v, Duration::from_millis(500));
    assert!(
        !v.lines(&t_new).iter().any(|l| l.contains("NEVER-REPLAYED")),
        "{}",
        v.dump()
    );

    // A view of a terminal ID does not survive a restart (Herdr's terminal
    // IDs change): it closes with a reason.
    let mut tv = open(&mut c, &m, json!({"terminal_id": t_new}), 80, 24);
    if let Err(e) = &tv {
        // The catalog may not have published the new terminal yet.
        assert_eq!(e["data"]["code"], "target_stale", "{e}");
        let tn = t_new.clone();
        m.until(&mut c, "restored terminal", move |st| {
            st.terminal(&tn).is_some()
        });
        tv = open(&mut c, &m, json!({"terminal_id": t_new}), 80, 24);
    }
    let mut tv = tv.unwrap();
    wait(&mut c, &mut tv, "terminal view", |v| prompt(v, &t_new));
    h.stop();
    h.start();
    wait(&mut c, &mut tv, "terminal view closed", |v| {
        v.closed.is_some()
    });
    assert_eq!(tv.closed.as_deref(), Some("target_gone"), "{}", tv.dump());
}

/// A tab view opened right after its workspace and tabs were created (and,
/// every other trial, right after another workspace's view was closed) gets
/// its members and a first frame, or ends with an error; it never stays
/// silent. At a large viewport Herdr's first surface usually arrives after
/// `open` returned (the open result has no `tab_id`), so the view's first
/// membership depends on its pump. `YB_TRIALS` (default 12)
/// sets the number of trials, `YB_SIZE` (default 250x70) the viewport.
#[test]
#[ignore = "set HERDR_BIN to a herdr v0.9.5 binary to run"]
fn views_of_fresh_tabs_get_members() {
    let trials: usize = std::env::var("YB_TRIALS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(12);
    let size: (u16, u16) = std::env::var("YB_SIZE")
        .ok()
        .and_then(|v| {
            let (c, r) = v.split_once('x')?;
            Some((c.parse().ok()?, r.parse().ok()?))
        })
        .unwrap_or((250, 70));
    let h = Herdr::started();
    let (_gw, mut c, mut m) = setup(&h);
    let mut previous: Option<String> = None;
    let mut silent = Vec::new();
    let mut tab_null_at_open = 0;
    for n in 0..trials {
        if n % 2 == 1 {
            if let Some(tab) = &previous {
                let mut pv = open(&mut c, &m, json!({"tab_id": tab}), 100, 30).unwrap();
                wait(&mut c, &mut pv, "previous view member", |v| {
                    !v.members.is_empty()
                });
                c.ok("terminal.view.close", json!({"view_id": pv.view_id}));
            }
        }
        let (ws, tab, term) = workspace(&mut c, &mut m, &h, &format!("fresh{n}"));
        for label in ["two", "three"] {
            run(
                &mut c,
                &m,
                "tab.create",
                json!({"workspace_id": ws, "label": label}),
            );
        }
        let mut v = open(&mut c, &m, json!({"tab_id": tab}), size.0, size.1).unwrap();
        if v.tab.is_none() {
            tab_null_at_open += 1;
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        while v.members.is_empty() && v.closed.is_none() {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() || !pump(&mut c, &mut v, left) {
                break;
            }
        }
        if v.members.is_empty() && v.closed.is_none() {
            silent.push(format!(
                "trial {n}: view {} of {tab} silent for 5 s",
                v.view_id
            ));
        } else if v.closed.is_none() {
            assert_eq!(v.terms(), vec![term.clone()], "trial {n}");
        }
        c.ok("terminal.view.close", json!({"view_id": v.view_id}));
        previous = Some(tab);
    }
    println!(
        "{trials} trials: {} silent views; tab_id null in {tab_null_at_open} open results",
        silent.len()
    );
    assert!(silent.is_empty(), "{silent:#?}");
}

/// The terminal device of a process (`ps -o tty=`: `pts/3` on Linux,
/// `ttys003` on macOS; there is no /proc on macOS).
fn tty_of(pid: u32) -> Option<std::path::PathBuf> {
    let out = std::process::Command::new("ps")
        .args(["-o", "tty=", "-p", &pid.to_string()])
        .output()
        .ok()?;
    let name = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    (!name.is_empty() && name != "?" && name != "??")
        .then(|| std::path::PathBuf::from("/dev").join(name))
}

// ---------------------------------------------------------------------------
// Hidden views (`visibility`)

/// Records every distinct PTY size of a tty, sampled until stopped (`stty
/// size` on the tty itself: no SIGWINCH, nothing written to the program).
struct SizeWatch {
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    seen: std::sync::Arc<std::sync::Mutex<Vec<(u16, u16)>>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl SizeWatch {
    fn start(h: &Herdr, pane: &str) -> SizeWatch {
        let r = h
            .call("pane.process_info", json!({"pane_id": pane}))
            .unwrap();
        let pid = r["process_info"]["shell_pid"].as_u64().unwrap() as u32;
        let tty = tty_of(pid).expect("the shell's tty");
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let (st, v) = (stop.clone(), seen.clone());
        let thread = std::thread::spawn(move || {
            while !st.load(std::sync::atomic::Ordering::Relaxed) {
                if let Some(size) = stty_of(&tty) {
                    let mut v = v.lock().unwrap();
                    if v.last() != Some(&size) {
                        v.push(size);
                    }
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        });
        SizeWatch {
            stop,
            seen,
            thread: Some(thread),
        }
    }

    fn finish(mut self) -> Vec<(u16, u16)> {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        self.seen.lock().unwrap().clone()
    }
}

fn stty_of(tty: &std::path::Path) -> Option<(u16, u16)> {
    let f = std::fs::File::open(tty).ok()?;
    let out = std::process::Command::new("stty")
        .arg("size")
        .stdin(f)
        .output()
        .ok()?;
    let text = String::from_utf8(out.stdout).ok()?;
    let mut parts = text.split_whitespace();
    Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
}

/// Herdr's active tab and focused pane (native ids).
fn herdr_focus(h: &Herdr) -> (String, String) {
    let snap = h.snapshot();
    (s(&snap["focused_tab_id"]), s(&snap["focused_pane_id"]))
}

/// The native tab and its first pane in workspace `ws_label`: the tab
/// labelled `label`, or (`None`) the one labelled with none of `others`.
fn native_tab(h: &Herdr, ws_label: &str, label: Option<&str>, others: &[&str]) -> (String, String) {
    let snap = h.snapshot();
    let ws = snap["workspaces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["label"] == ws_label)
        .unwrap()["workspace_id"]
        .clone();
    let tab = snap["tabs"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|t| t["workspace_id"] == ws)
        .find(|t| match label {
            Some(l) => t["label"] == l,
            None => !others.iter().any(|o| t["label"] == *o),
        })
        .map(|t| s(&t["tab_id"]))
        .unwrap();
    let pane = snap["panes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["tab_id"] == tab.as_str())
        .map(|p| s(&p["pane_id"]))
        .unwrap();
    (tab, pane)
}

fn visibility(c: &mut Client, v: &mut View, visible: bool) {
    let r = send(c, v, None, json!({"type": "visibility", "visible": visible}));
    assert!(r.get("result").is_some(), "visibility {visible}: {r}");
}

/// Check 1 (unchallenged) and check 3: a view hidden while no other client
/// takes its tab stays connected and keeps the tab at its size; output made
/// while hidden is on its screen when it is shown; hiding, the hidden view
/// and showing it again never change the PTY size; Herdr's active tab and
/// focused pane do not move because of the hidden view. Check 4 (backend
/// part): a hidden view of a closed tab closes, and nothing stays attached
/// once the client is gone.
#[test]
#[ignore = "set HERDR_BIN to a herdr v0.9.5 binary to run"]
fn hidden_view_unchallenged_stays_controller_and_live() {
    let h = Herdr::started();
    let (_gw, mut c, mut m) = setup(&h);
    let (ws, tab1, t1) = workspace(&mut c, &mut m, &h, "hidden1");
    let r = run(
        &mut c,
        &m,
        "tab.create",
        json!({"workspace_id": ws, "label": "second"}),
    );
    let (tab2, t2) = (s(&r["tab_id"]), s(&r["terminal_id"]));
    let t2c = t2.clone();
    m.until(&mut c, "second tab", move |st| st.terminal(&t2c).is_some());
    let (_ntab1, pane1) = native_tab(&h, "hidden1", None, &["second"]);
    let (ntab2, pane2) = native_tab(&h, "hidden1", Some("second"), &[]);
    let baseline = client_connections(&h);

    let mut va = open(&mut c, &m, json!({"tab_id": tab1}), 100, 30).unwrap();
    assert_eq!(va.mode, "rendered");
    wait(&mut c, &mut va, "A prompt", |v| prompt(v, &t1));
    send(&mut c, &mut va, None, json!({"type": "focus", "focused": true}));
    let a_size = (va.screens[&t1].rows, va.screens[&t1].cols);
    wait_for("A controls tab 1", || {
        (pty_size(&h, &pane1) == Some(a_size)).then_some(())
    });
    let sizes = SizeWatch::start(&h, &pane1);

    // Output that appears while the view is hidden.
    type_text(&mut c, &mut va, &t1, "sleep 2; echo HIDDEN-$((40+2))\n");
    visibility(&mut c, &mut va, false);
    // Hidden: terminal input is refused, nothing reaches Herdr.
    let r = send(
        &mut c,
        &mut va,
        Some(&t1),
        json!({"type": "semantic", "events": [{"kind": "text", "text": "NEVER"}]}),
    );
    assert_eq!(r["error"]["data"]["code"], "native_not_ready", "{r}");
    // Refused by the backend after the source's checks: the seq is used.
    va.next_seq += 1;

    // Another tab shown, as the app does when the user switches tabs.
    let mut vb = open(&mut c, &m, json!({"tab_id": tab2}), 100, 30).unwrap();
    wait(&mut c, &mut vb, "B prompt", |v| prompt(v, &t2));
    send(
        &mut c,
        &mut vb,
        Some(&t2),
        json!({"type": "focus", "focused": true}),
    );
    let focus_before = wait_for("herdr focuses tab 2", || {
        let f = herdr_focus(&h);
        (f == (ntab2.clone(), pane2.clone())).then_some(f)
    });
    assert_eq!(
        client_connections(&h),
        baseline + 2,
        "the hidden view stays connected"
    );

    // The output made while hidden arrives in the hidden view.
    wait(&mut c, &mut va, "hidden output", |v| {
        has_line(v, &t1, "HIDDEN-42")
    });
    drain(&mut c, &mut va, Duration::from_millis(500));
    assert_eq!(
        herdr_focus(&h),
        focus_before,
        "the hidden view moved herdr's focus"
    );
    assert_eq!(pty_size(&h, &pane1), Some(a_size));

    // Shown again: on screen before any new frame, no resize. (Herdr's
    // full repaint on showing yields a new frame only if a row differed.)
    assert!(has_line(&va, &t1, "HIDDEN-42"));
    visibility(&mut c, &mut va, true);
    // As opening: herdr's active tab follows the shown view.
    wait_for("herdr focuses tab 1 again", || {
        (herdr_focus(&h).0 != ntab2).then_some(())
    });
    drain(&mut c, &mut va, Duration::from_millis(500));
    let seen = sizes.finish();
    assert_eq!(seen, vec![a_size], "tab 1's PTY size changed: {seen:?}");
    assert!(has_line(&va, &t1, "HIDDEN-42"), "{}", va.dump());
    assert!(
        !va.lines(&t1).iter().any(|l| l.contains("NEVER")),
        "{}",
        va.dump()
    );
    // Input works again.
    type_text(&mut c, &mut va, &t1, "echo BACK-$((1+1))\n");
    wait(&mut c, &mut va, "input after showing", |v| {
        has_line(v, &t1, "BACK-2")
    });

    // Check 4 (backend part).
    visibility(&mut c, &mut vb, false);
    run(
        &mut c,
        &m,
        "tab.close",
        json!({"tab_id": tab2, "terminals": "end"}),
    );
    wait(&mut c, &mut vb, "hidden view of a closed tab closes", |v| {
        v.closed.is_some()
    });
    assert_eq!(vb.closed.as_deref(), Some("target_gone"), "{}", vb.dump());
    visibility(&mut c, &mut va, false);
    wait_for("the closed tab's view detached", || {
        (client_connections(&h) == baseline + 1).then_some(())
    });
    drop(c);
    wait_for("no view left after the client left", || {
        (client_connections(&h) == baseline).then_some(())
    });
}

/// Check 2 (challenged): while the view is hidden another Herdr client
/// takes the tab at its own size; the tab stays at that size (the hidden
/// view never takes it back), the hidden view keeps receiving frames at the
/// other client's geometry; shown again, the view claims the tab as opening
/// does.
#[test]
#[ignore = "set HERDR_BIN to a herdr v0.9.5 binary to run"]
fn hidden_view_challenged_yields_and_claims_when_shown() {
    let h = Herdr::started();
    let (_gw, mut c, mut m) = setup(&h);
    let (ws, tab1, t1) = workspace(&mut c, &mut m, &h, "hidden2");
    let r = run(
        &mut c,
        &m,
        "tab.create",
        json!({"workspace_id": ws, "label": "second"}),
    );
    let (tab2, t2) = (s(&r["tab_id"]), s(&r["terminal_id"]));
    let t2c = t2.clone();
    m.until(&mut c, "second tab", move |st| st.terminal(&t2c).is_some());
    let (ntab1, pane1) = native_tab(&h, "hidden2", None, &["second"]);

    let mut va = open(&mut c, &m, json!({"tab_id": tab1}), 100, 30).unwrap();
    wait(&mut c, &mut va, "A prompt", |v| prompt(v, &t1));
    let a_size = (va.screens[&t1].rows, va.screens[&t1].cols);
    wait_for("A controls tab 1", || {
        (pty_size(&h, &pane1) == Some(a_size)).then_some(())
    });
    visibility(&mut c, &mut va, false);
    let mut vb = open(&mut c, &m, json!({"tab_id": tab2}), 100, 30).unwrap();
    wait(&mut c, &mut vb, "B prompt", |v| prompt(v, &t2));

    // A second Herdr client takes tab 1 at 90x20 as the official one does:
    // it views the tab (`tab.focus`), has the window focus and types.
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let other = rt.block_on(async {
        let conn = herdr_client::ShellConnection::connect(
            h.api_socket().with_file_name("herdr-client.sock"),
            herdr_client::ShellOptions {
                cols: 90,
                rows: 20,
                ..herdr_client::ShellOptions::default()
            },
        )
        .await
        .expect("second herdr client");
        conn.view_tab(&ntab1).await.expect("tab.focus");
        conn.focus(true).await.unwrap();
        conn.send_input(
            &pane1,
            herdr_client::shell::input::type_text("echo FROM-OTHER\n"),
        )
        .await
        .unwrap();
        conn
    });
    let other_size = rt.block_on(async {
        let f = other
            .wait_frame(&pane1, TIMEOUT, |f| f.rows < a_size.0)
            .await
            .expect("the other client's frame of tab 1");
        (f.rows, f.cols)
    });
    wait_for("the other client controls tab 1", || {
        (pty_size(&h, &pane1) == Some(other_size)).then_some(())
    });
    let sizes = SizeWatch::start(&h, &pane1);
    // The hidden view keeps receiving frames, at the other client's size.
    wait(&mut c, &mut va, "the other client's output", |v| {
        has_line(v, &t1, "FROM-OTHER")
    });
    rt.block_on(async {
        other
            .send_input(
                &pane1,
                herdr_client::shell::input::type_text("echo AGAIN-$((3*3)); stty size\n"),
            )
            .await
            .unwrap();
    });
    // The program runs at the other client's size; Herdr draws it into
    // the hidden view's own viewport.
    wait(&mut c, &mut va, "later output while hidden", |v| {
        has_line(v, &t1, "AGAIN-9") && stty_size(&v.lines(&t1)) == Some(other_size)
    });
    assert_eq!(va.screens[&t1].rows, a_size.0, "{}", va.dump());
    // A resize asked for while hidden is kept, not sent.
    let r = send(
        &mut c,
        &mut va,
        None,
        json!({"type": "resize", "cols": 110, "rows": 32}),
    );
    assert!(r.get("result").is_some(), "{r}");
    std::thread::sleep(Duration::from_millis(1500));
    let seen = sizes.finish();
    assert_eq!(seen, vec![other_size], "yahui changed tab 1's PTY: {seen:?}");

    // Shown: the view claims tab 1 at its (new) size, as opening does.
    visibility(&mut c, &mut va, true);
    wait(&mut c, &mut va, "a frame at the view's own size", |v| {
        v.screens[&t1].rows == 32 && v.screens[&t1].cols > other_size.1
    });
    let shown = (va.screens[&t1].rows, va.screens[&t1].cols);
    wait_for("the shown view controls tab 1", || {
        (pty_size(&h, &pane1) == Some(shown)).then_some(())
    });
    drop(other);
    drop(rt);
}
