//! Stream-mode terminal views against a real, private herdr-core:
//! `yahui-gateway source --backend herdr-core` through the bridge, driven
//! with yahui-protocol messages. The test is the client's emulator: it
//! decodes `full`/`append` output with `vt100` and sends `bytes` (and
//! `automatic`) input.
//!
//! Run with `HC_BIN=/path/to/hc cargo test -p yahui-backend-core --
//! --include-ignored`.

mod common;

use base64::Engine as _;
use common::*;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::time::{Duration, Instant};
use yahui_protocol::catalog::{CatalogState, Freshness};

const HEADLESS: (u16, u16) = (200, 120);
/// Lines the test's emulator keeps above its screen (more than a paint's
/// history, `PAINT_HISTORY`).
const SCROLLBACK: usize = 5000;

/// One terminal as the test's emulator sees it.
struct Screen {
    vt: vt100::Parser,
    fulls: usize,
    appends: usize,
    appended_bytes: usize,
    /// Size changes in the stream (`append` with `cols`/`rows`).
    resizes: usize,
    /// The last bytes received (to find queries in the raw stream).
    raw: Vec<u8>,
}

impl Screen {
    fn lines(&self) -> Vec<String> {
        let (_, cols) = self.vt.screen().size();
        self.vt
            .screen()
            .rows(0, cols)
            .map(|r| r.trim_end().to_owned())
            .collect()
    }

    /// Every line the emulator holds, the history above the screen first.
    /// `vt100` shows at most a screen's height of history at once, so the
    /// screen is made tall enough for all of it while reading (rows added
    /// below, taken away again after).
    fn all_lines(&mut self) -> Vec<String> {
        let (rows, cols) = self.vt.screen().size();
        self.vt.set_scrollback(usize::MAX);
        let above = self.vt.screen().scrollback();
        self.vt.set_size(rows + above as u16, cols);
        self.vt.set_scrollback(above);
        let out = self
            .vt
            .screen()
            .rows(0, cols)
            .take(above + rows as usize)
            .map(|r| r.trim_end().to_owned())
            .collect();
        self.vt.set_scrollback(0);
        self.vt.set_size(rows, cols);
        out
    }

    fn feed(&mut self, data: &[u8]) {
        self.vt.process(data);
        self.raw.extend_from_slice(data);
        let n = self.raw.len();
        if n > 65536 {
            self.raw.drain(..n - 65536);
        }
    }

    /// Sets the grid as a terminal emulator does (the backend's and the
    /// client's alike): when the grid loses rows, the cursor's line stays on
    /// the screen and the lines above it move up, the rows below it go.
    /// `vt100` alone cuts the bottom rows and moves the cursor onto a line
    /// still on the screen.
    fn resize(&mut self, cols: u16, rows: u16) {
        let (row, _) = self.vt.screen().cursor_position();
        if row >= rows {
            let up = row + 1 - rows;
            self.vt.process(format!("\x1b[{up}S\x1b[{up}A").as_bytes());
        }
        self.vt.set_size(rows, cols);
    }
}

/// A view as a client tracks it.
struct View {
    view_id: String,
    epoch: String,
    mode: String,
    tab: Option<String>,
    sequence: u64,
    next_seq: u64,
    members: Vec<(String, Option<u16>, Option<u16>)>,
    screens: HashMap<String, Screen>,
    connected: bool,
    resets: usize,
    closed: Option<String>,
    /// Every member size any membership event announced.
    sizes_seen: std::collections::BTreeSet<(String, u16, u16)>,
    /// The open result's `terminal_sizes`.
    terminal_sizes: bool,
}

impl View {
    fn terms(&self) -> Vec<String> {
        self.members.iter().map(|m| m.0.clone()).collect()
    }

    fn sizes(&self) -> Vec<(String, u16, u16)> {
        self.members
            .iter()
            .map(|(t, c, r)| (t.clone(), c.unwrap_or(0), r.unwrap_or(0)))
            .collect()
    }

    fn lines(&self, t: &str) -> Vec<String> {
        self.screens.get(t).map(Screen::lines).unwrap_or_default()
    }

    /// A line that is `text`, possibly after a shell prompt (`# `): input
    /// typed ahead of the prompt is echoed before it, so output can follow
    /// the prompt on its line.
    fn has_line(&self, t: &str, text: &str) -> bool {
        self.count_lines(t, text) > 0
    }

    fn count_lines(&self, t: &str, text: &str) -> usize {
        self.lines(t)
            .iter()
            .filter(|l| unprompted(l) == text)
            .count()
    }

    fn fulls(&self, t: &str) -> usize {
        self.screens.get(t).map_or(0, |s| s.fulls)
    }

    fn dump(&self) -> String {
        let mut out = format!(
            "view {} connected={} closed={:?} resets={} members={:?}\n",
            self.view_id, self.connected, self.closed, self.resets, self.members
        );
        for (t, s) in &self.screens {
            let (r, c) = s.vt.screen().size();
            out += &format!(
                "--- {t} {c}x{r} ({} fulls, {} appends)\n{}\n",
                s.fulls,
                s.appends,
                s.lines().join("\n")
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
                    let keep = self.terms();
                    self.screens.retain(|t, _| keep.contains(t));
                    self.sizes_seen.extend(self.sizes());
                    // A size change comes in the output, in order with the
                    // bytes (a `full` frame at the new size, or a size change
                    // in the stream): membership never resizes the emulator
                    // (it could jump ahead of bytes drawn at the old size).
                }
                "state" => self.connected = e["connected"] == true,
                "output" => {
                    let t = e["terminal_id"].as_str().unwrap().to_owned();
                    assert!(
                        self.terms().contains(&t),
                        "output of {t}, not a member {:?}",
                        self.members
                    );
                    let data = base64::engine::general_purpose::STANDARD
                        .decode(e["data"].as_str().unwrap())
                        .unwrap();
                    match e["kind"].as_str().unwrap() {
                        "full" => {
                            let cols = e["cols"].as_u64().unwrap() as u16;
                            let rows = e["rows"].as_u64().unwrap() as u16;
                            let fulls = self.screens.get(&t).map_or(0, |s| s.fulls) + 1;
                            // A fresh emulator at the paint's size: the
                            // paint brings the history above the screen.
                            let mut s = Screen {
                                vt: vt100::Parser::new(rows, cols, SCROLLBACK),
                                fulls,
                                appends: self.screens.get(&t).map_or(0, |s| s.appends),
                                appended_bytes: self
                                    .screens
                                    .get(&t)
                                    .map_or(0, |s| s.appended_bytes),
                                resizes: self.screens.get(&t).map_or(0, |s| s.resizes),
                                raw: Vec::new(),
                            };
                            s.feed(&data);
                            self.screens.insert(t, s);
                        }
                        "append" => {
                            let s = self.screens.get_mut(&t).unwrap_or_else(|| {
                                panic!("append for {t} before its full frame: {e}")
                            });
                            // A size change in the stream: the grid changes
                            // here, before the bytes, the lines kept.
                            if let (Some(c), Some(r)) = (e["cols"].as_u64(), e["rows"].as_u64()) {
                                s.resize(c as u16, r as u16);
                                s.resizes += 1;
                            }
                            s.appends += 1;
                            s.appended_bytes += data.len();
                            s.feed(&data);
                        }
                        k => panic!("unknown output kind {k}"),
                    }
                }
                "error" => self.closed = Some(e["code"].as_str().unwrap_or("?").to_owned()),
                _ => {}
            }
        }
        if p["closed"] == true && self.closed.is_none() {
            self.closed = Some("closed".into());
        }
    }
}

fn unprompted(mut l: &str) -> &str {
    while let Some(rest) = l.strip_prefix("# ").or_else(|| l.strip_prefix("$ ")) {
        l = rest;
    }
    l
}

fn b64(data: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(data)
}

fn open_on(c: &mut Client, m: &Mirror, target: Value, cols: u16, rows: u16) -> Result<View, Value> {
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
        members: r["terminals"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| {
                (
                    s(&t["terminal_id"]),
                    t["cols"].as_u64().map(|c| c as u16),
                    t["rows"].as_u64().map(|c| c as u16),
                )
            })
            .collect(),
        screens: HashMap::new(),
        connected: false,
        resets: 0,
        closed: None,
        sizes_seen: Default::default(),
        terminal_sizes: r["terminal_sizes"] == true,
    })
}

/// Opens a tab view with each terminal's own size (`terminals`).
fn open_sized(c: &mut Client, m: &Mirror, tab: &str, cols: u16, rows: u16, terminals: Value) -> View {
    let v = open(c, m, json!({"tab_id": tab, "terminals": terminals}), cols, rows);
    assert!(v.terminal_sizes, "herdr-core views take a size per terminal");
    v
}

fn open(c: &mut Client, m: &Mirror, target: Value, cols: u16, rows: u16) -> View {
    let v = open_on(c, m, target, cols, rows).unwrap_or_else(|e| panic!("open failed: {e}"));
    assert_eq!(v.mode, "stream", "herdr-core views are streams");
    v
}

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

fn input(c: &mut Client, v: &mut View, term: Option<&str>, input: Value) -> Value {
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

/// Types `text` as the emulator would encode it (plain bytes).
fn type_bytes(c: &mut Client, v: &mut View, term: &str, text: &str) {
    let r = input(
        c,
        v,
        Some(term),
        json!({"type": "bytes", "data": b64(text.as_bytes())}),
    );
    assert!(
        r.get("result").is_some(),
        "bytes refused: {r}\n{}",
        v.dump()
    );
}

fn ok_input(c: &mut Client, v: &mut View, i: Value) {
    let r = input(c, v, None, i);
    assert!(
        r.get("result").is_some(),
        "input refused: {r}\n{}",
        v.dump()
    );
}

/// The core address behind a public terminal ID.
fn addr(core: &Core, gw: &Gateway, m: &Mirror, public: &str) -> String {
    core.terminals()
        .into_keys()
        .find(|a| m.term_id(gw, a) == public)
        .unwrap_or_else(|| panic!("no core terminal behind {public}"))
}

fn core_size(core: &Core, address: &str) -> (u16, u16) {
    let t = core.terminal(address);
    (
        t["cols"].as_u64().unwrap() as u16,
        t["rows"].as_u64().unwrap() as u16,
    )
}

fn wait_core_size(core: &Core, address: &str, size: (u16, u16)) {
    wait_for(&format!("{address} at {size:?}"), || {
        (core_size(core, address) == size).then_some(())
    });
}

fn live(st: &CatalogState) -> bool {
    st.runtimes().any(|r| r.freshness == Freshness::Live)
}

fn started() -> (Core, Gateway, Client, Mirror) {
    let core = Core::started();
    let gw = Gateway::new(&core);
    let (mut c, mut m) = connect(&gw);
    m.until(&mut c, "live runtime", live);
    assert!(
        m.runtime()
            .capabilities
            .iter()
            .any(|k| k == "terminal.view"),
        "the runtime advertises terminal views"
    );
    (core, gw, c, m)
}

/// `workspace.create` in the work folder: (tab, pane, terminal).
fn workspace(c: &mut Client, m: &mut Mirror, core: &Core) -> (String, String, String) {
    let r = run(c, m, "workspace.create", json!({"folder": core.work()}));
    ids_resolve(m, c, &r);
    (s(&r["tab_id"]), s(&r["pane_id"]), s(&r["terminal_id"]))
}

/// Lines that say the source attached to a terminal.
fn attach_lines(gw: &Gateway) -> usize {
    gw.log()
        .lines()
        .filter(|l| l.contains("yahui_backend_core::view") && l.contains(" attached "))
        .count()
}

fn vim_argv(path: &str) -> Value {
    json!([
        "vim",
        "-u",
        "NONE",
        "-N",
        "-n",
        "-c",
        "set laststatus=2",
        path
    ])
}

fn row(v: &View, t: &str, n: usize) -> String {
    v.lines(t).get(n).cloned().unwrap_or_default()
}

// ---------------------------------------------------------------------------

#[test]
#[ignore = "set HC_BIN to a herdr-core (hc) 0.1.21 binary to run"]
fn a_terminal_view_of_a_shell() {
    let (core, gw, mut c, mut m) = started();
    for (f, body) in [
        ("alpha.txt", "a"),
        ("beta.txt", "b"),
        ("note.txt", "note-contents-42\n"),
    ] {
        std::fs::write(core.work().join(f), body).unwrap();
    }
    let (tab, _, t1) = workspace(&mut c, &mut m, &core);
    let a1 = addr(&core, &gw, &m, &t1);

    // Nothing is attached until a client asks: the terminal runs headless.
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(core_size(&core, &a1), HEADLESS, "nobody attached yet");
    assert_eq!(attach_lines(&gw), 0, "the source attached without a view");

    let mut v = open(&mut c, &m, json!({"terminal_id": t1}), 100, 30);
    assert_eq!(
        v.tab.as_deref(),
        Some(tab.as_str()),
        "the tab it is placed in"
    );
    assert_eq!(v.sizes(), [(t1.clone(), 100, 30)]);
    wait(&mut c, &mut v, "the first full frame", |v| {
        v.fulls(&t1) == 1 && v.connected
    });
    wait_core_size(&core, &a1, (100, 30));

    type_bytes(&mut c, &mut v, &t1, "echo hello-yahui\r");
    wait(&mut c, &mut v, "echo", |v| v.has_line(&t1, "hello-yahui"));
    type_bytes(&mut c, &mut v, &t1, "ls\r");
    wait(&mut c, &mut v, "ls", |v| {
        v.lines(&t1)
            .iter()
            .any(|l| l.contains("alpha.txt") && l.contains("beta.txt"))
    });
    type_bytes(&mut c, &mut v, &t1, "cat note.txt\r");
    wait(&mut c, &mut v, "cat", |v| {
        v.has_line(&t1, "note-contents-42")
    });
    type_bytes(&mut c, &mut v, &t1, "stty size\r");
    wait(&mut c, &mut v, "stty size", |v| v.has_line(&t1, "30 100"));
    assert_eq!(v.fulls(&t1), 1, "one full frame, the rest appended");

    // Wrong-mode input is refused before anything is written.
    let r = input(
        &mut c,
        &mut v,
        Some(&t1),
        json!({"type": "semantic", "events": [{"kind": "text", "text": "x"}]}),
    );
    assert_eq!(r["error"]["data"]["code"], "invalid_input", "{r}");

    // Resizing a terminal view resizes its attach.
    ok_input(
        &mut c,
        &mut v,
        json!({"type": "resize", "cols": 90, "rows": 20}),
    );
    wait_core_size(&core, &a1, (90, 20));
    wait(&mut c, &mut v, "the new size in the membership", |v| {
        v.sizes() == [(t1.clone(), 90, 20)]
    });
    type_bytes(&mut c, &mut v, &t1, "stty size\r");
    wait(&mut c, &mut v, "stty size after resize", |v| {
        v.has_line(&t1, "20 90")
    });

    // Closing the last view detaches: the terminal is headless again.
    let r = c.ok("terminal.view.close", json!({"view_id": v.view_id}));
    assert_eq!(r["closed"], true);
    wait_core_size(&core, &a1, HEADLESS);
    wait_for("the release in the log", || {
        gw.log()
            .contains("terminal view released; every attach detached")
            .then_some(())
    });
}

#[test]
#[ignore = "set HC_BIN to a herdr-core (hc) 0.1.21 binary to run"]
fn vim_in_an_unplaced_terminal() {
    let (core, gw, mut c, mut m) = started();
    let file = core.work().join("edited.txt");
    let path = file.to_string_lossy().into_owned();
    let r = run(
        &mut c,
        &m,
        "terminal.create",
        json!({"folder": core.work(), "argv": vim_argv(&path)}),
    );
    ids_resolve(&mut m, &mut c, &r);
    let t = s(&r["terminal_id"]);
    assert!(
        m.state
            .panes()
            .all(|p| p.content.terminal_id().map(|x| x.as_str()) != Some(t.as_str())),
        "the terminal is not placed"
    );
    let mut v = open(&mut c, &m, json!({"terminal_id": t}), 80, 24);
    assert_eq!(v.tab, None, "an unplaced terminal has no tab");
    // The status line names the file on every redraw (vim's startup message
    // is gone after the resize to 80x24, so it is not waited for).
    wait(&mut c, &mut v, "vim's status line", |v| {
        row(v, &t, 22).starts_with("edited.txt") && row(v, &t, 1) == "~"
    });
    type_bytes(&mut c, &mut v, &t, "i");
    wait(&mut c, &mut v, "insert mode", |v| {
        row(v, &t, 23).contains("INSERT")
    });
    type_bytes(&mut c, &mut v, &t, "hello yahui");
    wait(&mut c, &mut v, "typed text", |v| {
        row(v, &t, 0) == "hello yahui"
    });
    type_bytes(&mut c, &mut v, &t, "\x1b");
    wait(&mut c, &mut v, "normal mode", |v| {
        !row(v, &t, 23).contains("INSERT")
    });
    type_bytes(&mut c, &mut v, &t, ":wq\r");
    // vim exits: the terminal finished, so the single-terminal view closes.
    wait(&mut c, &mut v, "the view to close", |v| v.closed.is_some());
    assert_eq!(v.closed.as_deref(), Some("target_gone"), "{}", v.dump());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "hello yahui\n");
    drop(gw);
}

#[test]
#[ignore = "set HC_BIN to a herdr-core (hc) 0.1.21 binary to run"]
fn a_tab_view_with_two_panes_follows_the_layout() {
    let (core, gw, mut c, mut m) = started();
    let (tab, p1, t1) = workspace(&mut c, &mut m, &core);
    let r = run(
        &mut c,
        &m,
        "pane.split",
        json!({"pane_id": p1, "direction": "right", "ratio": 0.3, "terminal": {}}),
    );
    ids_resolve(&mut m, &mut c, &r);
    let t2 = s(&r["terminal_id"]);
    let (a1, a2) = (addr(&core, &gw, &m, &t1), addr(&core, &gw, &m, &t2));

    // 101 columns: 100 shared, 100 * 0.3 = 30 | 70.
    let mut v = open(&mut c, &m, json!({"tab_id": tab}), 101, 30);
    assert_eq!(v.sizes(), [(t1.clone(), 30, 30), (t2.clone(), 70, 30)]);
    wait(&mut c, &mut v, "both full frames", |v| {
        v.fulls(&t1) == 1 && v.fulls(&t2) == 1
    });
    wait_core_size(&core, &a1, (30, 30));
    wait_core_size(&core, &a2, (70, 30));

    type_bytes(&mut c, &mut v, &t1, "echo left-$((1+1))\r");
    type_bytes(&mut c, &mut v, &t2, "echo right-$((2+2))\r");
    wait(&mut c, &mut v, "both outputs", |v| {
        v.has_line(&t1, "left-2") && v.has_line(&t2, "right-4")
    });
    assert!(
        !v.lines(&t1).iter().any(|l| l.contains("right-")),
        "each stream shows only its own program\n{}",
        v.dump()
    );
    assert!(!v.lines(&t2).iter().any(|l| l.contains("left-")));
    type_bytes(&mut c, &mut v, &t1, "stty size\r");
    type_bytes(&mut c, &mut v, &t2, "stty size\r");
    wait(&mut c, &mut v, "stty in both", |v| {
        v.has_line(&t1, "30 30") && v.has_line(&t2, "30 70")
    });

    // Resizing the view resizes both: 120 * 0.3 = 36 | 84.
    ok_input(
        &mut c,
        &mut v,
        json!({"type": "resize", "cols": 121, "rows": 40}),
    );
    wait(&mut c, &mut v, "members at the new geometry", |v| {
        v.sizes() == [(t1.clone(), 36, 40), (t2.clone(), 84, 40)]
    });
    type_bytes(&mut c, &mut v, &t1, "stty size\r");
    type_bytes(&mut c, &mut v, &t2, "stty size\r");
    wait(&mut c, &mut v, "stty after resize", |v| {
        v.has_line(&t1, "40 36") && v.has_line(&t2, "40 84")
    });

    // A layout change through Yahui while viewing: 120 * 0.75 = 90 | 30.
    run(
        &mut c,
        &m,
        "layout.set_ratio",
        json!({"tab_id": tab, "path": [], "ratio": 0.75}),
    );
    wait(&mut c, &mut v, "members after set_ratio", |v| {
        v.sizes() == [(t1.clone(), 90, 40), (t2.clone(), 30, 40)]
    });
    wait_core_size(&core, &a1, (90, 40));
    wait_core_size(&core, &a2, (30, 40));
    type_bytes(&mut c, &mut v, &t1, "stty size\r");
    type_bytes(&mut c, &mut v, &t2, "stty size\r");
    wait(&mut c, &mut v, "stty after set_ratio", |v| {
        v.has_line(&t1, "40 90") && v.has_line(&t2, "40 30")
    });
}

/// Each terminal at the client's size for it (a client that stacks narrow
/// panes draws each one as wide as the tab); the client's new size for a
/// terminal this view leads is a RESIZE, reaching the client as a size change
/// in the stream (no new paint), another viewer's size as one `full` frame at
/// it; the lines stay; a layout change leaves client-sized terminals alone.
#[test]
#[ignore = "set HC_BIN to a herdr-core (hc) 0.1.21 binary to run"]
fn a_tab_view_sizes_each_terminal_by_the_client() {
    let (core, gw, mut c, mut m) = started();
    let (tab, p1, t1) = workspace(&mut c, &mut m, &core);
    let r = run(
        &mut c,
        &m,
        "pane.split",
        json!({"pane_id": p1, "direction": "right", "ratio": 0.3, "terminal": {}}),
    );
    ids_resolve(&mut m, &mut c, &r);
    let t2 = s(&r["terminal_id"]);
    let (a1, a2) = (addr(&core, &gw, &m, &t1), addr(&core, &gw, &m, &t2));

    // Herdr-core's layout at 101 x 30 would give 30 | 70; the client draws
    // them stacked and asks 90 x 12 and 90 x 14.
    let mut v = open_sized(
        &mut c,
        &m,
        &tab,
        101,
        30,
        json!([{"terminal_id": t1, "cols": 90, "rows": 12}, {"terminal_id": t2, "cols": 90, "rows": 14}]),
    );
    assert_eq!(v.sizes(), [(t1.clone(), 90, 12), (t2.clone(), 90, 14)]);
    wait(&mut c, &mut v, "both full frames", |v| v.fulls(&t1) == 1 && v.fulls(&t2) == 1);
    wait_core_size(&core, &a1, (90, 12));
    wait_core_size(&core, &a2, (90, 14));
    for i in 1..=6 {
        type_bytes(&mut c, &mut v, &t1, &format!("echo line-$(({i}*11))\r"));
    }
    wait(&mut c, &mut v, "six lines", |v| v.has_line(&t1, "line-66"));

    // A new size for t1 only, which this view leads: a RESIZE on its attach,
    // so a size change in the stream and no new paint; the core takes the
    // size, the lines stay.
    ok_input(
        &mut c,
        &mut v,
        json!({"type": "resize", "cols": 101, "rows": 30,
               "terminals": [{"terminal_id": t1, "cols": 70, "rows": 10}]}),
    );
    wait(&mut c, &mut v, "t1's size change to 70 x 10", |v| {
        v.screens[&t1].resizes == 1 && v.screens[&t1].vt.screen().size() == (10, 70)
    });
    wait_core_size(&core, &a1, (70, 10));
    wait(&mut c, &mut v, "membership at 70 x 10", |v| {
        v.sizes() == [(t1.clone(), 70, 10), (t2.clone(), 90, 14)]
    });
    let settle = Instant::now() + Duration::from_secs(1);
    while pump(&mut c, &mut v, settle.saturating_duration_since(Instant::now())) {}
    assert_eq!(v.fulls(&t1), 1, "no new paint for a size this view leads\n{}", v.dump());
    assert_eq!(v.screens[&t1].resizes, 1, "{}", v.dump());
    assert!(v.has_line(&t1, "line-55") && v.has_line(&t1, "line-66"), "{}", v.dump());
    assert_eq!(v.fulls(&t2), 1, "t2 kept its size: no new paint");
    assert_eq!(core_size(&core, &a2), (90, 14));
    let long = "x".repeat(60);
    type_bytes(&mut c, &mut v, &t1, &format!("echo {long}; stty size\r"));
    wait(&mut c, &mut v, "typed text at 70 columns", |v| {
        v.has_line(&t1, &long) && v.has_line(&t1, "10 70")
    });

    // Another viewer takes t1's size: exactly one paint at it.
    let mut c2 = gw.bridge();
    c2.hello();
    let mut vb = open(&mut c2, &m, json!({"terminal_id": t1}), 80, 20);
    wait(&mut c2, &mut vb, "B's frame", |v| v.fulls(&t1) == 1);
    wait_core_size(&core, &a1, (80, 20));
    wait(&mut c, &mut v, "t1's paint at B's size", |v| {
        v.fulls(&t1) == 2 && v.screens[&t1].vt.screen().size() == (20, 80)
    });
    let settle = Instant::now() + Duration::from_secs(1);
    while pump(&mut c, &mut v, settle.saturating_duration_since(Instant::now())) {}
    assert_eq!(v.fulls(&t1), 2, "one paint for another viewer's size\n{}", v.dump());
    assert_eq!(v.screens[&t1].resizes, 1, "{}", v.dump());
    // B leaves: the core gives the size back, and this view's paint at it follows.
    c2.ok("terminal.view.close", json!({"view_id": vb.view_id}));
    wait_core_size(&core, &a1, (70, 10));
    wait(&mut c, &mut v, "t1's paint at 70 x 10 again", |v| {
        v.fulls(&t1) == 3 && v.screens[&t1].vt.screen().size() == (10, 70)
    });

    // A layout change: the client sized both, so the source sends nothing.
    let fulls = (v.fulls(&t1), v.fulls(&t2));
    run(
        &mut c,
        &m,
        "layout.set_ratio",
        json!({"tab_id": tab, "path": [], "ratio": 0.75}),
    );
    let deadline = Instant::now() + Duration::from_secs(2);
    while pump(&mut c, &mut v, deadline.saturating_duration_since(Instant::now())) {}
    assert_eq!((v.fulls(&t1), v.fulls(&t2)), fulls, "{}", v.dump());
    assert_eq!(core_size(&core, &a1), (70, 10));
    assert_eq!(core_size(&core, &a2), (90, 14));
}

#[test]
#[ignore = "set HC_BIN to a herdr-core (hc) 0.1.21 binary to run"]
fn membership_follows_the_catalog_while_viewing() {
    let (core, gw, mut c, mut m) = started();
    let (tab, p1, t1) = workspace(&mut c, &mut m, &core);
    let mut v = open(&mut c, &m, json!({"tab_id": tab}), 101, 30);
    assert_eq!(v.sizes(), [(t1.clone(), 101, 30)]);
    wait(&mut c, &mut v, "the first frame", |v| v.fulls(&t1) == 1);

    // A split adds a member with its own full frame: 50 | 50.
    let r = run(
        &mut c,
        &m,
        "pane.split",
        json!({"pane_id": p1, "direction": "right", "terminal": {}}),
    );
    ids_resolve(&mut m, &mut c, &r);
    let (p2, t2) = (s(&r["pane_id"]), s(&r["terminal_id"]));
    wait(&mut c, &mut v, "the new member", |v| {
        v.sizes() == [(t1.clone(), 50, 30), (t2.clone(), 50, 30)] && v.fulls(&t2) == 1
    });
    type_bytes(&mut c, &mut v, &t2, "echo in-the-new-pane\r");
    wait(&mut c, &mut v, "typing into the new member", |v| {
        v.has_line(&t2, "in-the-new-pane")
    });

    // pane.close ends it: it leaves the view, t1 gets the whole width back.
    run(
        &mut c,
        &m,
        "pane.close",
        json!({"pane_id": p2, "terminal": "end"}),
    );
    wait(&mut c, &mut v, "the member to leave", |v| {
        v.sizes() == [(t1.clone(), 101, 30)]
    });
    let r = input(
        &mut c,
        &mut v,
        Some(&t2),
        json!({"type": "bytes", "data": b64(b"x")}),
    );
    assert!(r.get("error").is_some(), "input to a departed member: {r}");

    // terminal.end of a member: it leaves too. 29 rows shared: 15 / 14.
    let r = run(
        &mut c,
        &m,
        "pane.split",
        json!({"pane_id": p1, "direction": "down", "terminal": {}}),
    );
    ids_resolve(&mut m, &mut c, &r);
    let t3 = s(&r["terminal_id"]);
    wait(&mut c, &mut v, "the third member", |v| {
        v.sizes() == [(t1.clone(), 101, 15), (t3.clone(), 101, 14)] && v.fulls(&t3) == 1
    });
    run(&mut c, &m, "terminal.end", json!({"terminal_id": t3}));
    wait(&mut c, &mut v, "the ended member to leave", |v| {
        v.terms() == [t1.clone()]
    });
    assert!(v.closed.is_none(), "the tab view stays open");

    // Closing the tab closes the view.
    run(
        &mut c,
        &m,
        "tab.close",
        json!({"tab_id": tab, "terminals": "end"}),
    );
    wait(&mut c, &mut v, "the view to close", |v| v.closed.is_some());
    assert_eq!(v.closed.as_deref(), Some("target_gone"), "{}", v.dump());
    drop(gw);
}

/// A terminal joins the tab in two steps, as a split adds it: first labeled
/// into the tab (shown where its labels place it, right of the last pane),
/// then placed below by the document. Every member is attached once: the
/// move reaches the client as a size change in each stream, not a new paint.
#[test]
#[ignore = "set HC_BIN to a herdr-core (hc) 0.1.21 binary to run"]
fn a_terminal_placed_in_two_steps_is_painted_once() {
    let (core, gw, mut c, mut m) = started();
    let (tab, _, t1) = workspace(&mut c, &mut m, &core);
    // Writes the document (a new workspace is labels only).
    run(&mut c, &m, "tab.rename", json!({"tab_id": tab, "label": "main"}));
    let mut v = open(&mut c, &m, json!({"tab_id": tab}), 101, 30);
    wait(&mut c, &mut v, "the first frame", |v| v.fulls(&t1) == 1);
    type_bytes(&mut c, &mut v, &t1, "echo before-the-split\r");
    wait(&mut c, &mut v, "t1's line", |v| v.has_line(&t1, "before-the-split"));

    // Step one: labeled into the tab, in no pane of the document yet.
    let (mut doc, _) = core.doc();
    let space = s(&doc["spaces"][0]["id"]);
    let ntab = s(&doc["spaces"][0]["tabs"][0]["id"]);
    let work = core.work();
    let a3 = core.run_bg(&[
        "--cwd",
        work.to_str().unwrap(),
        "--label",
        &format!("herdr.space={space}"),
        "--label",
        &format!("herdr.tab={ntab}"),
        "sh",
    ]);
    let t3 = m.term_id(&gw, &a3);
    wait(&mut c, &mut v, "the labeled terminal right of t1", |v| {
        v.sizes() == [(t1.clone(), 50, 30), (t3.clone(), 50, 30)] && v.fulls(&t3) == 1
    });

    // Step two: the document puts it below t1.
    let root = &mut doc["spaces"][0]["tabs"][0]["root"];
    let mut below = json!({"id": "p-below", "type": "block", "content": {"terminal": a3}});
    if let Some(size) = root["children"][0].get("size") {
        below["size"] = size.clone();
    }
    root["type"] = "column".into();
    root["children"].as_array_mut().unwrap().push(below);
    core.doc_set(doc);
    wait(&mut c, &mut v, "t3 below t1", |v| {
        v.sizes() == [(t1.clone(), 101, 15), (t3.clone(), 101, 14)]
            && v.screens[&t1].vt.screen().size() == (15, 101)
            && v.screens[&t3].vt.screen().size() == (14, 101)
    });
    wait_core_size(&core, &a3, (101, 14));
    let settle = Instant::now() + Duration::from_secs(2);
    while pump(&mut c, &mut v, settle.saturating_duration_since(Instant::now())) {}
    assert_eq!(
        (v.fulls(&t1), v.fulls(&t3)),
        (1, 1),
        "each member painted once\n{}",
        v.dump()
    );
    assert!(v.has_line(&t1, "before-the-split"), "{}", v.dump());
    type_bytes(&mut c, &mut v, &t3, "stty size\r");
    wait(&mut c, &mut v, "t3's stty", |v| v.has_line(&t3, "14 101"));
    drop(gw);
}

#[test]
#[ignore = "set HC_BIN to a herdr-core (hc) 0.1.21 binary to run"]
fn two_connections_share_a_terminal_by_the_cores_size_rule() {
    let (core, gw, mut c, mut m) = started();
    let (_, _, t1) = workspace(&mut c, &mut m, &core);
    let a1 = addr(&core, &gw, &m, &t1);
    let mut va = open(&mut c, &m, json!({"terminal_id": t1}), 80, 24);
    wait(&mut c, &mut va, "A's frame", |v| v.fulls(&t1) == 1);
    wait_core_size(&core, &a1, (80, 24));

    let mut c2 = gw.bridge();
    c2.hello();
    let mut vb = open(&mut c2, &m, json!({"terminal_id": t1}), 100, 30);
    wait(&mut c2, &mut vb, "B's frame", |v| v.fulls(&t1) == 1);
    // B attached last: the core sizes the terminal for B, and A is told.
    wait_core_size(&core, &a1, (100, 30));
    wait(&mut c, &mut va, "A sees B's size", |v| {
        v.sizes() == [(t1.clone(), 100, 30)]
    });

    // A types: A is the most recent active viewer and takes the size back.
    type_bytes(&mut c, &mut va, &t1, "echo from-a\r");
    wait_core_size(&core, &a1, (80, 24));
    wait(&mut c2, &mut vb, "B sees A's size", |v| {
        v.sizes() == [(t1.clone(), 80, 24)]
    });
    wait(&mut c, &mut va, "A sees its output", |v| {
        v.has_line(&t1, "from-a")
    });
    wait(&mut c2, &mut vb, "B sees A's output", |v| {
        v.has_line(&t1, "from-a")
    });

    // B types: both streams show it, neither is corrupted.
    type_bytes(&mut c2, &mut vb, &t1, "echo from-b-$((3*3))\r");
    wait_core_size(&core, &a1, (100, 30));
    wait(&mut c2, &mut vb, "B's output", |v| {
        v.has_line(&t1, "from-b-9")
    });
    wait(&mut c, &mut va, "A sees B's output", |v| {
        v.has_line(&t1, "from-b-9")
    });
    type_bytes(&mut c, &mut va, &t1, "stty size\r");
    wait(&mut c, &mut va, "A's stty", |v| v.has_line(&t1, "24 80"));
    wait(&mut c2, &mut vb, "B sees A's stty", |v| {
        v.has_line(&t1, "24 80")
    });

    // Focus is activity too: B gains focus and takes the size.
    let r = input(
        &mut c2,
        &mut vb,
        None,
        json!({"type": "focus", "focused": true}),
    );
    assert!(r.get("result").is_some(), "{r}");
    wait_core_size(&core, &a1, (100, 30));

    // B leaves: A, the remaining viewer, sets the size.
    c2.ok("terminal.view.close", json!({"view_id": vb.view_id}));
    wait_core_size(&core, &a1, (80, 24));
    wait(&mut c, &mut va, "A's size again", |v| {
        v.sizes() == [(t1.clone(), 80, 24)]
    });
}

/// Every paint brings the terminal's history (every attach asks for it): a view opened after the output has
/// the earlier
/// lines above its screen, and a view repainted because another viewer took
/// the size starts afresh from that paint, every line still there once.
#[test]
#[ignore = "set HC_BIN to a herdr-core (hc) 0.1.21 binary to run"]
fn every_paint_brings_the_history_above_the_screen() {
    let (core, gw, mut c, mut m) = started();
    let (_, _, t1) = workspace(&mut c, &mut m, &core);
    let a1 = addr(&core, &gw, &m, &t1);
    let mut va = open(&mut c, &m, json!({"terminal_id": t1}), 80, 24);
    wait(&mut c, &mut va, "A's frame", |v| v.fulls(&t1) == 1);
    wait_core_size(&core, &a1, (80, 24));
    type_bytes(
        &mut c,
        &mut va,
        &t1,
        "for i in $(seq 1 300); do echo line-$i; done; echo printed-$((6*7))\r",
    );
    wait(&mut c, &mut va, "the lines", |v| v.has_line(&t1, "printed-42"));

    // A view opened now: its first paint has the earlier lines above its screen.
    let mut c2 = gw.bridge();
    c2.hello();
    let mut vb = open(&mut c2, &m, json!({"terminal_id": t1}), 100, 30);
    wait(&mut c2, &mut vb, "B's paint", |v| {
        v.fulls(&t1) == 1 && v.has_line(&t1, "printed-42")
    });
    numbered_once(&mut vb, &t1, "B's first paint");

    // B took the size: A attaches again and starts afresh from that paint.
    wait_core_size(&core, &a1, (100, 30));
    wait(&mut c, &mut va, "A's paint at B's size", |v| {
        v.fulls(&t1) == 2
            && v.screens[&t1].vt.screen().size() == (30, 100)
            && v.has_line(&t1, "printed-42")
    });
    numbered_once(&mut va, &t1, "A after another viewer took the size");
}

/// `line-1` … `line-300` each once and in order in all the lines `v` holds
/// for `t`, the first of them above the screen.
fn numbered_once(v: &mut View, t: &str, what: &str) {
    let lines = v.screens.get_mut(t).unwrap().all_lines();
    let numbered: Vec<u32> = lines
        .iter()
        .filter_map(|l| unprompted(l).strip_prefix("line-")?.parse().ok())
        .collect();
    assert_eq!(
        numbered,
        (1..=300).collect::<Vec<u32>>(),
        "{what}: every line once, in order\n{}",
        lines.join("\n")
    );
    assert!(
        !v.has_line(t, "line-1"),
        "{what}: line-1 is above the screen\n{}",
        v.dump()
    );
}

/// Another viewer takes the size back right after this view's open took it.
/// Both moves of the core's size can reach the record before the view looks
/// at it once (it then shows the value from before the open); the view's
/// grid still ends at the core's size: a `full` frame at the other viewer's
/// size while it keeps the size, and every grid at the core's size once all
/// is quiet.
#[test]
#[ignore = "set HC_BIN to a herdr-core (hc) 0.1.21 binary to run"]
fn a_size_taken_back_right_after_the_open_is_followed() {
    let (core, gw, mut c, mut m) = started();
    let (_, _, t1) = workspace(&mut c, &mut m, &core);
    let a1 = addr(&core, &gw, &m, &t1);
    let mut c2 = gw.bridge();
    c2.hello();
    let mut vb = open(&mut c2, &m, json!({"terminal_id": t1}), 100, 30);
    wait(&mut c2, &mut vb, "B's frame", |v| v.fulls(&t1) == 1);
    wait_core_size(&core, &a1, (100, 30));

    // B gains focus again and again (activity without bytes to the program)
    // while A opens: the core takes A's size at A's attach and B's back at
    // B's next focus, a few milliseconds later.
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let focusing = {
        let stop = stop.clone();
        std::thread::spawn(move || {
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                // Refused only while B's own view re-attaches.
                input(&mut c2, &mut vb, None, json!({"type": "focus", "focused": true}));
                std::thread::sleep(Duration::from_millis(2));
            }
            (c2, vb)
        })
    };
    let mut va = open(&mut c, &m, json!({"terminal_id": t1}), 80, 24);
    wait(&mut c, &mut va, "A's paint at B's size", |v| {
        v.fulls(&t1) >= 2 && v.screens[&t1].vt.screen().size() == (30, 100)
    });
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let (mut c2, mut vb) = focusing.join().unwrap();

    // Quiet for longer than the settle time with an attach on top: each
    // grid is at the core's size, whichever viewer holds it now.
    let quiet = Instant::now() + Duration::from_secs(3);
    while Instant::now() < quiet {
        pump(&mut c, &mut va, Duration::from_millis(20));
        pump(&mut c2, &mut vb, Duration::from_millis(20));
    }
    let (cols, rows) = core_size(&core, &a1);
    assert_eq!(va.screens[&t1].vt.screen().size(), (rows, cols), "{}", va.dump());
    assert_eq!(vb.screens[&t1].vt.screen().size(), (rows, cols), "{}", vb.dump());
    assert_eq!(va.sizes(), [(t1.clone(), cols, rows)], "{}", va.dump());
}

#[test]
#[ignore = "set HC_BIN to a herdr-core (hc) 0.1.21 binary to run"]
fn automatic_replies_reach_the_program_without_taking_the_size() {
    let (core, gw, mut c, mut m) = started();
    let (_, _, t1) = workspace(&mut c, &mut m, &core);
    let a1 = addr(&core, &gw, &m, &t1);
    // XTGETTCAP is a query the core's own screen does not answer, so it is
    // passed to the viewers (unlike DSR/DA, which the core answers itself).
    let query: &[u8] = b"\x1bP+q544e\x1b\\";
    let reply: &[u8] = b"\x1bP1+r544e=7961687569\x1b\\";
    let hex: String = reply.iter().map(|b| format!("{b:02x}")).collect();
    let script = format!(
        "read go; stty raw -echo; printf 'ask:\\033P+q544e\\033\\\\'; \
         r=$(dd bs=1 count={} 2>/dev/null | od -An -tx1 | tr -d ' \\n'); \
         stty sane; printf '\\ngot:%s\\n' \"$r\"; sleep 600",
        reply.len()
    );
    let r = run(
        &mut c,
        &m,
        "terminal.create",
        json!({"folder": core.work(), "argv": ["sh", "-c", script]}),
    );
    ids_resolve(&mut m, &mut c, &r);
    let tq = s(&r["terminal_id"]);

    let mut v = open(&mut c, &m, json!({"terminal_id": tq}), 80, 24);
    wait(&mut c, &mut v, "the frame", |v| v.fulls(&tq) == 1);
    type_bytes(&mut c, &mut v, &tq, "go\r");
    wait(&mut c, &mut v, "the query in the raw stream", |v| {
        v.screens[&tq].raw.windows(query.len()).any(|w| w == query)
    });
    let r = input(
        &mut c,
        &mut v,
        Some(&tq),
        json!({"type": "automatic", "data": b64(reply)}),
    );
    assert!(r.get("result").is_some(), "{r}");
    wait(&mut c, &mut v, "the program got the reply", |v| {
        v.has_line(&tq, &format!("got:{hex}"))
    });

    // A theme becomes the core's display facts: the core answers the
    // program's background-color query (OSC 11) with it.
    let osc = "read go; stty raw -echo; printf '\\033]11;?\\033\\\\'; \
               r=$(dd bs=1 count=25 2>/dev/null | tr -d '\\033'); stty sane; printf '\\nbg:%s\\n' \"$r\"; sleep 600";
    let r = run(
        &mut c,
        &m,
        "terminal.create",
        json!({"folder": core.work(), "argv": ["sh", "-c", osc]}),
    );
    ids_resolve(&mut m, &mut c, &r);
    let tc = s(&r["terminal_id"]);
    let mut vc = open(&mut c, &m, json!({"terminal_id": tc}), 80, 24);
    wait(&mut c, &mut vc, "the frame", |v| v.fulls(&tc) == 1);
    let bad = input(
        &mut c,
        &mut vc,
        None,
        json!({"type": "theme", "appearance": "dark", "foreground": "white", "background": "#102030"}),
    );
    assert_eq!(bad["error"]["data"]["code"], "invalid_input", "{bad}");
    // Admitted by the source, refused by the backend: the sequence is used.
    vc.next_seq += 1;
    ok_input(
        &mut c,
        &mut vc,
        json!({"type": "theme", "appearance": "dark", "foreground": "#f0f0f0", "background": "#102030"}),
    );
    type_bytes(&mut c, &mut vc, &tc, "go\r");
    wait(&mut c, &mut vc, "the color reply", |v| {
        v.lines(&tc)
            .iter()
            .any(|l| l.contains("bg:]11;rgb:1010/2020/3030"))
    });

    // Not activity: with two viewers on t1, the one that did not attach last
    // answers automatically and the size stays with the other.
    let mut va = open(&mut c, &m, json!({"terminal_id": t1}), 80, 24);
    wait(&mut c, &mut va, "A's frame", |v| v.fulls(&t1) == 1);
    let mut c2 = gw.bridge();
    c2.hello();
    let mut vb = open(&mut c2, &m, json!({"terminal_id": t1}), 100, 30);
    wait(&mut c2, &mut vb, "B's frame", |v| v.fulls(&t1) == 1);
    wait_core_size(&core, &a1, (100, 30));
    // A DA1 answer, as an emulator sends it; only the frame kind matters here.
    let r = input(
        &mut c,
        &mut va,
        Some(&t1),
        json!({"type": "automatic", "data": b64(b"\x1b[?62;22c")}),
    );
    assert!(r.get("result").is_some(), "{r}");
    std::thread::sleep(Duration::from_millis(700)); // nothing happens
    assert_eq!(
        core_size(&core, &a1),
        (100, 30),
        "an automatic reply is not activity"
    );
    type_bytes(&mut c, &mut va, &t1, " ");
    wait_core_size(&core, &a1, (80, 24));
    drop(c2);
}

#[test]
#[ignore = "set HC_BIN to a herdr-core (hc) 0.1.21 binary to run"]
fn a_slow_client_gets_a_repaint_and_stays_bounded() {
    let (core, gw, mut c, mut m) = started();
    let (_, _, t1) = workspace(&mut c, &mut m, &core);
    let mut v = open(&mut c, &m, json!({"terminal_id": t1}), 80, 24);
    wait(&mut c, &mut v, "the frame", |v| v.fulls(&t1) == 1);
    let pid = gw.daemon_pid().unwrap();
    let hwm = || peak_memory(pid);
    let before = hwm();
    let done = core.work().join("burst.done");
    // About 69 MB of output while the client does not read. (`-f %.0f`:
    // BSD seq on macOS prints large numbers as 8e+06 by default.)
    let lines = 8_000_000u64;
    let total: u64 = (1..=lines).map(|n| n.to_string().len() as u64 + 2).sum();
    c.pause_reading();
    let id = c.send(
        "terminal.view.send",
        json!({"view_id": v.view_id, "seq": v.next_seq.to_string(), "source_epoch": v.epoch,
               "terminal_id": t1,
               "input": {"type": "bytes",
                         "data": b64(format!("seq -f %.0f 1 {lines}; echo burst-done-$((6*7)); touch burst.done\r").as_bytes())}}),
    );
    v.next_seq += 1;
    let deadline = Instant::now() + Duration::from_secs(120);
    while !done.exists() {
        assert!(Instant::now() < deadline, "the burst did not finish");
        std::thread::sleep(Duration::from_millis(50));
    }
    let grown = hwm().saturating_sub(before);
    eprintln!("source peak RSS grew by {grown} bytes for {total} bytes of output");
    c.resume_reading();
    let r = c.response(&id);
    assert!(r.get("result").is_some(), "{r}");
    wait(&mut c, &mut v, "the final screen", |v| {
        v.has_line(&t1, "burst-done-42")
    });
    let lines_now = v.lines(&t1);
    let at = lines_now
        .iter()
        .position(|l| unprompted(l) == "burst-done-42")
        .unwrap();
    assert_eq!(
        lines_now[at - 1],
        lines.to_string(),
        "the last line of seq\n{}",
        v.dump()
    );
    assert!(
        v.fulls(&t1) >= 2,
        "a repaint after the overflow\n{}",
        v.dump()
    );
    let s = &v.screens[&t1];
    assert!(
        (s.appended_bytes as u64) < total,
        "the backlog was dropped, not delivered: {} of {total}",
        s.appended_bytes
    );
    assert!(
        grown < 40 << 20,
        "the source's peak memory grew by {grown} bytes for {total} bytes of output"
    );
    let log = gw.log();
    assert!(
        log.contains("stream overflow: attaching again for a fresh paint"),
        "the overflow was handled by a new attach"
    );
    // Attaching again never left the terminal without a viewer: its size
    // never changed (the core would have made it headless in between).
    assert_eq!(
        v.sizes_seen.iter().cloned().collect::<Vec<_>>(),
        [(t1.clone(), 80, 24)],
        "the size stayed while repainting"
    );
    assert_eq!(core_size(&core, &addr(&core, &gw, &m, &t1)), (80, 24));
    // Live again: typing works after the repaint.
    type_bytes(&mut c, &mut v, &t1, "echo after-$((5+5))\r");
    wait(&mut c, &mut v, "typing after the repaint", |v| {
        v.has_line(&t1, "after-10")
    });
}

#[test]
#[ignore = "set HC_BIN to a herdr-core (hc) 0.1.21 binary to run"]
fn a_core_restart_resets_and_reattaches() {
    let (core, gw, mut c, mut m) = started();
    let (tab, _, t1) = workspace(&mut c, &mut m, &core);
    let mut v = open(&mut c, &m, json!({"tab_id": tab}), 80, 24);
    wait(&mut c, &mut v, "the frame", |v| {
        v.fulls(&t1) == 1 && v.connected
    });
    type_bytes(&mut c, &mut v, &t1, "echo before-$((2*50))\r");
    wait(&mut c, &mut v, "output before", |v| {
        v.has_line(&t1, "before-100")
    });
    let old_epoch = v.epoch.clone();
    let old_pid = core.pid();
    let resets = v.resets;

    let out = core.hc(&["server", "restart"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_ne!(core.pid(), old_pid);
    wait(&mut c, &mut v, "reset and a new full frame", |v| {
        v.resets > resets && v.connected && v.fulls(&t1) >= 1
    });
    assert_ne!(v.epoch, old_epoch);
    assert_eq!(
        v.terms(),
        std::slice::from_ref(&t1),
        "the kept terminal is a member again"
    );
    // `server restart` keeps the program running (its holder survives): the
    // new full frame still shows what it printed before.
    assert!(
        v.has_line(&t1, "before-100"),
        "the same shell continues\n{}",
        v.dump()
    );
    // Input for the old epoch is refused, never replayed.
    let mut stale = View {
        epoch: old_epoch,
        ..dummy(&v)
    };
    let r = input(
        &mut c,
        &mut stale,
        Some(&t1),
        json!({"type": "bytes", "data": b64(b"x")}),
    );
    assert!(r.get("error").is_some(), "{r}");
    type_bytes(&mut c, &mut v, &t1, "echo after-$((2*60))\r");
    wait(&mut c, &mut v, "output after", |v| {
        v.has_line(&t1, "after-120")
    });
    assert!(
        v.count_lines(&t1, "before-100") <= 1,
        "nothing typed before the restart ran again\n{}",
        v.dump()
    );
    drop(gw);
}

/// A copy of `v`'s identity (view id and sequence) for sending input.
fn dummy(v: &View) -> View {
    View {
        view_id: v.view_id.clone(),
        epoch: v.epoch.clone(),
        mode: v.mode.clone(),
        tab: v.tab.clone(),
        sequence: v.sequence,
        next_seq: v.next_seq,
        members: v.members.clone(),
        screens: HashMap::new(),
        connected: v.connected,
        resets: v.resets,
        closed: None,
        sizes_seen: Default::default(),
        terminal_sizes: v.terminal_sizes,
    }
}

#[test]
#[ignore = "set HC_BIN to a herdr-core (hc) 0.1.21 binary to run"]
fn a_core_stop_and_start_keeps_kept_terminals_and_drops_the_rest() {
    let (core, gw, mut c, mut m) = started();
    let (tab, _, t1) = workspace(&mut c, &mut m, &core);
    let r = run(
        &mut c,
        &m,
        "terminal.create",
        json!({"folder": core.work()}),
    );
    ids_resolve(&mut m, &mut c, &r);
    let loose = s(&r["terminal_id"]);
    let mut vt = open(&mut c, &m, json!({"tab_id": tab}), 80, 24);
    wait(&mut c, &mut vt, "the tab's frame", |v| v.fulls(&t1) == 1);
    let mut vl = open(&mut c, &m, json!({"terminal_id": loose}), 80, 24);
    wait(&mut c, &mut vl, "the loose terminal's frame", |v| {
        v.fulls(&loose) == 1
    });
    let resets = vt.resets;

    core.stop();
    core.start();
    // The kept terminal runs again (a fresh shell) and is attached again.
    wait(&mut c, &mut vt, "the tab view back", |v| {
        v.resets > resets && v.connected && v.fulls(&t1) >= 1
    });
    assert_eq!(vt.terms(), std::slice::from_ref(&t1));
    type_bytes(&mut c, &mut vt, &t1, "echo again-$((3+4))\r");
    wait(&mut c, &mut vt, "typing after the restart", |v| {
        v.has_line(&t1, "again-7")
    });
    // The loose terminal was not kept: it ended with the stop; its view closes.
    wait(&mut c, &mut vl, "the loose view to close", |v| {
        v.closed.is_some()
    });
    assert_eq!(vl.closed.as_deref(), Some("target_gone"), "{}", vl.dump());
    drop(gw);
}

/// A process's peak memory in bytes: Linux `VmHWM` (peak resident set);
/// macOS has no /proc, so its lifetime peak physical footprint
/// (`proc_pid_rusage`, `RUSAGE_INFO_V4`), the measure macOS limits memory by.
#[cfg(target_os = "linux")]
fn peak_memory(pid: i32) -> u64 {
    let s = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
    let l = s.lines().find(|l| l.starts_with("VmHWM:")).unwrap();
    l.split_whitespace().nth(1).unwrap().parse::<u64>().unwrap() * 1024
}

#[cfg(target_os = "macos")]
fn peak_memory(pid: i32) -> u64 {
    let mut info = std::mem::MaybeUninit::<libc::rusage_info_v4>::zeroed();
    // SAFETY: the buffer is a rusage_info_v4, the flavor asked for.
    let r = unsafe { libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V4, info.as_mut_ptr().cast()) };
    assert_eq!(r, 0, "proc_pid_rusage({pid}): {}", std::io::Error::last_os_error());
    // SAFETY: filled by proc_pid_rusage.
    unsafe { info.assume_init() }.ri_lifetime_max_phys_footprint
}
