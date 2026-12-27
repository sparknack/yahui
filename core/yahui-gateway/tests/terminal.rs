//! The terminal protocol (`terminal.view.*`) through the bridge with the fake
//! backend: open/close, limits, permission, preconditions, sequence and
//! input rules, both view modes, slow-consumer rules, reset, membership,
//! catalog traffic next to a flooded view, and cleanup.
//!
//! Fake sessions: `main` serves stream views (herdr-core-like), `lite`
//! rendered views (Herdr-like). Native IDs of the seed world: main
//! tab-1 "edit" (term-1 | term-2), tab-2 "run" (term-3), term-5 unplaced;
//! lite tab-1 "1" (term-1).

mod common;

use base64::Engine as _;
use common::*;
use serde_json::{json, Value};
use std::time::{Duration, Instant};

fn b64(s: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(s)
}

fn unb64(v: &Value) -> Vec<u8> {
    base64::engine::general_purpose::STANDARD
        .decode(v.as_str().unwrap())
        .unwrap()
}

/// One open view as a client tracks it.
struct View {
    view_id: String,
    epoch: String,
    mode: String,
    sequence: u64,
    next_seq: u64,
    terminals: Vec<String>,
}

struct T {
    c: Client,
    m: Mirror,
    machine: String,
}

impl T {
    fn new(env: &Env) -> T {
        let mut c = env.bridge();
        let machine = hello_machine(&mut c);
        let m = Mirror::watch(&mut c, &machine);
        T { c, m, machine }
    }

    fn rt(&self, session: &str) -> yahui_protocol::catalog::Runtime {
        self.m.runtime(session)
    }

    fn tab(&self, session: &str, label: &str) -> String {
        let rt = self.rt(session).id;
        self.m
            .state
            .tabs()
            .find(|t| {
                t.label == label
                    && self
                        .m
                        .state
                        .workspace(t.workspace_id.as_str())
                        .is_some_and(|w| w.runtime_id == rt)
            })
            .unwrap_or_else(|| panic!("no tab {label} in {session}"))
            .id
            .0
            .clone()
    }

    /// Public terminal IDs of a tab, in layout order.
    fn tab_terminals(&self, tab: &str) -> Vec<String> {
        let t = self.m.state.tab(tab).unwrap();
        t.pane_ids
            .iter()
            .filter_map(|p| {
                self.m
                    .state
                    .pane(p.as_str())
                    .and_then(|p| p.content.terminal_id().map(|t| t.0.clone()))
            })
            .collect()
    }

    fn open_params(&self, session: &str, target: Value, cols: u16, rows: u16) -> Value {
        let mut p = json!({
            "machine_id": self.machine,
            "runtime_epoch": self.rt(session).epoch,
            "cols": cols,
            "rows": rows,
            "theme": {"appearance": "light", "foreground": "#24292f", "background": "#ffffff"},
        });
        for (k, v) in target.as_object().unwrap() {
            p[k] = v.clone();
        }
        p
    }

    fn open(&mut self, session: &str, target: Value) -> View {
        let p = self.open_params(session, target, 81, 24);
        open_with(&mut self.c, p)
    }
}

fn open_with(c: &mut Client, p: Value) -> View {
    let r = c.ok("terminal.view.open", p);
    assert_eq!(r["input_seq"], "0");
    let view_id = r["view_id"].as_str().unwrap().to_owned();
    assert!(
        view_id.starts_with("tv_") && view_id.len() > 20,
        "{view_id}"
    );
    View {
        view_id,
        epoch: r["source_epoch"].as_str().unwrap().to_owned(),
        mode: r["mode"].as_str().unwrap().to_owned(),
        sequence: 0,
        next_seq: 1,
        terminals: r["terminals"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["terminal_id"].as_str().unwrap().to_owned())
            .collect(),
    }
}

/// Next `terminal.view.event` of `v` (others stay queued), checking that
/// `sequence` increases by one and that a changed epoch comes with `reset`.
fn try_event(c: &mut Client, v: &mut View, timeout: Duration) -> Option<Value> {
    let s = v.view_id.clone();
    let n = c.try_notification_where(timeout, |n| {
        n["method"] == "terminal.view.event" && n["params"]["view_id"] == s.as_str()
    })?;
    let p = n["params"].clone();
    let seq: u64 = p["sequence"].as_str().unwrap().parse().unwrap();
    assert_eq!(seq, v.sequence + 1, "sequence must increase by one: {p}");
    v.sequence = seq;
    let epoch = p["source_epoch"].as_str().unwrap();
    if epoch != v.epoch {
        assert_eq!(p["reset"], true, "a new epoch needs reset: {p}");
        v.epoch = epoch.to_owned();
    }
    Some(p)
}

fn event(c: &mut Client, v: &mut View) -> Value {
    try_event(c, v, TIMEOUT).expect("timed out waiting for a terminal.view.event")
}

/// Events until `pred` holds for one event; returns everything seen.
fn events_until(
    c: &mut Client,
    v: &mut View,
    what: &str,
    pred: impl Fn(&Value) -> bool,
) -> Vec<Value> {
    let mut seen = Vec::new();
    let deadline = Instant::now() + TIMEOUT;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let p = try_event(c, v, left).unwrap_or_else(|| panic!("timed out waiting for {what}"));
        let done = p["events"].as_array().unwrap().iter().any(&pred);
        seen.push(p);
        if done {
            return seen;
        }
    }
}

fn outputs(ps: &[Value]) -> Vec<Value> {
    ps.iter()
        .flat_map(|p| p["events"].as_array().unwrap().clone())
        .filter(|e| e["type"] == "output")
        .collect()
}

fn send(c: &mut Client, v: &mut View, terminal: Option<&str>, input: Value) -> Value {
    let mut p = json!({
        "view_id": v.view_id,
        "seq": v.next_seq.to_string(),
        "source_epoch": v.epoch,
        "input": input,
    });
    if let Some(t) = terminal {
        p["terminal_id"] = json!(t);
    }
    let r = c.call("terminal.view.send", p);
    if r.get("result").is_some() {
        assert_eq!(r["result"]["input_seq"], v.next_seq.to_string());
        assert_eq!(r["result"]["state"], "forwarded");
        v.next_seq += 1;
    }
    r
}

fn send_ok(c: &mut Client, v: &mut View, terminal: Option<&str>, input: Value) {
    let r = send(c, v, terminal, input);
    assert!(r.get("result").is_some(), "send failed: {r}");
}

fn send_err(c: &mut Client, v: &mut View, terminal: Option<&str>, input: Value) -> Value {
    let r = send(c, v, terminal, input);
    assert!(r.get("error").is_some(), "send unexpectedly succeeded: {r}");
    r["error"].clone()
}

fn fake_views(c: &mut Client) -> Value {
    c.ok("fake.views", json!({}))
}

/// The fake's view ID of a view, by its client key and target.
fn only_view(c: &mut Client) -> String {
    let v = fake_views(c);
    assert_eq!(v["open"], 1, "{v}");
    v["views"][0]["view_id"].as_str().unwrap().to_owned()
}

/// The first chunk marker in the outputs.
fn markers_first(outs: &[Value]) -> Option<u64> {
    let s = outs.iter().map(text_of).collect::<String>();
    let i = s.find("chunk-")?;
    let rest = &s[i + 6..];
    rest[..rest.find("\r\n")?].parse().ok()
}

/// Starts a paced flood and waits until all of it was produced.
fn flood_and_wait(c: &mut Client, params: Value) -> Value {
    let r = c.ok("fake.flood", params);
    let id = r["flood_id"].clone();
    wait_for("flood done", || {
        let st = c.ok("fake.flood_status", json!({"flood_id": id}));
        (st["done"] == true).then_some(st)
    })
}

fn bytes_input(s: &str) -> Value {
    json!({"type": "bytes", "data": b64(s.as_bytes())})
}

fn text_of(e: &Value) -> String {
    String::from_utf8_lossy(&unb64(&e["data"])).into_owned()
}

#[test]
fn open_initial_events_and_close() {
    let env = Env::new();
    let mut t = T::new(&env);
    // Rendered (lite): one terminal; first notification is reset + view + state.
    let lite_tab = t.tab("lite", "1");
    let lite_terms = t.tab_terminals(&lite_tab);
    let mut r = t.open("lite", json!({"tab_id": lite_tab}));
    assert_eq!(r.mode, "rendered");
    assert_eq!(r.terminals, lite_terms);
    let first = event(&mut t.c, &mut r);
    assert_eq!(first["reset"], true);
    let ev = first["events"].as_array().unwrap();
    assert_eq!(ev[0]["type"], "view");
    assert_eq!(ev[0]["tab_id"], lite_tab.as_str());
    assert_eq!(ev[0]["terminals"][0]["terminal_id"], lite_terms[0].as_str());
    assert_eq!(ev[1], json!({"type": "state", "connected": true}));
    let second = event(&mut t.c, &mut r);
    assert_eq!(second["reset"], false);
    let out = &second["events"][0];
    assert_eq!(out["type"], "output");
    assert_eq!(out["kind"], "full");
    assert_eq!(out["terminal_id"], lite_terms[0].as_str());
    assert_eq!(out["cols"], 81);

    // Stream (main): a two-terminal tab with geometry from the layout.
    let edit = t.tab("main", "edit");
    let edit_terms = t.tab_terminals(&edit);
    let mut s = t.open("main", json!({"tab_id": edit}));
    assert_eq!(s.mode, "stream");
    assert_eq!(s.terminals, edit_terms);
    let ps = events_until(&mut t.c, &mut s, "both full frames", |e| {
        e["type"] == "output" && e["terminal_id"] == edit_terms[1].as_str()
    });
    let outs = outputs(&ps);
    assert_eq!(outs.len(), 2, "{ps:?}");
    assert!(outs.iter().all(|o| o["kind"] == "full"));
    assert_eq!(outs[0]["cols"], 40);
    // A terminal inside a tab opens its tab's view, filtered.
    let mut f = t.open("main", json!({"terminal_id": edit_terms[1]}));
    assert_eq!(f.terminals, vec![edit_terms[1].clone()]);
    let p = event(&mut t.c, &mut f);
    assert_eq!(p["events"][0]["tab_id"], edit.as_str());

    let fv = fake_views(&mut t.c);
    assert_eq!(fv["open"], 3);
    assert!(fv["views"]
        .as_array()
        .unwrap()
        .iter()
        .all(|v| v["client_key"].as_str().unwrap().starts_with("local-")));

    // Close: the backend view is released; closing again is a no-op.
    let r2 = t.c.ok("terminal.view.close", json!({"view_id": r.view_id}));
    assert_eq!(r2, json!({"closed": true}));
    assert_eq!(fake_views(&mut t.c)["open"], 2);
    let r2 = t.c.ok("terminal.view.close", json!({"view_id": r.view_id}));
    assert_eq!(r2, json!({"closed": false}));
    let e = send_err(
        &mut t.c,
        &mut r,
        None,
        json!({"type": "focus", "focused": true}),
    );
    assert_eq!(code(&e), "view_not_found");
    // No events after the close.
    assert!(try_event(&mut t.c, &mut r, Duration::from_millis(200)).is_none());

    // Sessions belong to their connection.
    let mut other = env.bridge();
    hello_machine(&mut other);
    let e = other.err(
        "terminal.view.send",
        json!({"view_id": s.view_id, "seq": "1", "source_epoch": s.epoch,
               "input": {"type": "focus", "focused": true}}),
    );
    assert_eq!(code(&e), "view_not_found");
    assert!(other
        .err("terminal.view.close", json!({"view_id": 3}))
        .get("code")
        .is_some());
    assert_eq!(
        other.ok("terminal.view.close", json!({"view_id": s.view_id})),
        json!({"closed": false})
    );
}

#[test]
fn at_most_max_views_per_connection() {
    const MAX: usize = yahui_protocol::terminal::MAX_VIEWS_PER_CONNECTION;
    let env = Env::new();
    let mut t = T::new(&env);
    let tab = t.tab("main", "run");
    let mut views = Vec::new();
    for _ in 0..MAX {
        views.push(t.open("main", json!({"tab_id": tab})));
    }
    let p = t.open_params("main", json!({"tab_id": tab}), 80, 24);
    let e = t.c.err("terminal.view.open", p.clone());
    assert_eq!(code(&e), "resource_limit");
    assert_eq!(e["data"]["details"]["max_views"], MAX);
    assert_eq!(fake_views(&mut t.c)["open"], MAX);
    // Another connection has its own.
    let mut other = env.bridge();
    hello_machine(&mut other);
    let v = open_with(&mut other, p.clone());
    // Closing one frees a slot.
    t.c.ok("terminal.view.close", json!({"view_id": views[0].view_id}));
    open_with(&mut t.c, p);
    other.ok("terminal.view.close", json!({"view_id": v.view_id}));
}

#[test]
fn permission_preconditions_and_params() {
    let env = Env::new();
    let mut t = T::new(&env);
    let tab = t.tab("main", "run");
    let p = t.open_params("main", json!({"tab_id": tab}), 80, 24);
    let read = json!({"client_id": "hub-client-1", "permission": "read"});
    let control = json!({"client_id": "hub-client-1", "permission": "control"});
    let e =
        t.c.call_with("terminal.view.open", p.clone(), Some(read.clone()));
    assert_eq!(code(&e["error"]), "forbidden");
    let r =
        t.c.call_with("terminal.view.open", p.clone(), Some(control));
    let view_id = r["result"]["view_id"].as_str().unwrap().to_owned();
    let epoch = r["result"]["source_epoch"].as_str().unwrap().to_owned();
    // The hub's client key reaches the backend.
    let fv = fake_views(&mut t.c);
    assert_eq!(fv["views"][0]["client_key"], "hub-client-1");
    // Sending needs control too (and does not consume the seq).
    let e = t.c.call_with(
        "terminal.view.send",
        json!({"view_id": view_id, "seq": "1", "source_epoch": epoch,
               "input": {"type": "focus", "focused": true}}),
        Some(read),
    );
    assert_eq!(code(&e["error"]), "forbidden");
    let r = t.c.call(
        "terminal.view.send",
        json!({"view_id": view_id, "seq": "1", "source_epoch": epoch,
               "input": {"type": "focus", "focused": true}}),
    );
    assert_eq!(r["result"]["state"], "forwarded", "{r}");

    // Epoch precondition and targets.
    let mut stale = p.clone();
    stale["runtime_epoch"] = json!("e999");
    assert_eq!(code(&t.c.err("terminal.view.open", stale)), "target_stale");
    let mut gone = p.clone();
    gone["tab_id"] = json!("tab_nope");
    assert_eq!(code(&t.c.err("terminal.view.open", gone)), "target_stale");
    let mut wrong_machine = p.clone();
    wrong_machine["machine_id"] = json!("m_other");
    assert_eq!(
        code(&t.c.err("terminal.view.open", wrong_machine)),
        "target_stale"
    );
    let mut both = p.clone();
    both["terminal_id"] = json!("x");
    assert_eq!(t.c.err("terminal.view.open", both)["code"], -32602);
    let mut neither = p.clone();
    neither.as_object_mut().unwrap().remove("tab_id");
    assert_eq!(t.c.err("terminal.view.open", neither)["code"], -32602);
    let mut tiny = p.clone();
    tiny["cols"] = json!(1);
    assert_eq!(t.c.err("terminal.view.open", tiny)["code"], -32602);
    // A view has a theme from its open on.
    let mut themeless = p.clone();
    themeless.as_object_mut().unwrap().remove("theme");
    assert_eq!(t.c.err("terminal.view.open", themeless)["code"], -32602);
    // A finished (unplaced) terminal cannot be viewed.
    let finished =
        t.m.state
            .terminals()
            .find(|x| x.lifecycle.as_str() == "finished")
            .unwrap()
            .id
            .0
            .clone();
    let pt = t.open_params("main", json!({"terminal_id": finished}), 80, 24);
    assert_eq!(code(&t.c.err("terminal.view.open", pt)), "target_stale");
    // An unplaced live terminal is viewed alone.
    let unplaced =
        t.m.state
            .unplaced_terminals(Some(t.rt("main").id.as_str()))
            .into_iter()
            .find(|x| x.lifecycle.as_str() == "live" && x.parent_terminal_id.is_none())
            .unwrap()
            .id
            .0
            .clone();
    let mut u = t.open("main", json!({"terminal_id": unplaced}));
    let first = event(&mut t.c, &mut u);
    assert!(first["events"][0].get("tab_id").is_none());

    // A runtime without the capability: capability_unavailable.
    t.c.ok(
        "fake.capability",
        json!({"session": "main", "name": "terminal.view", "on": false}),
    );
    let rt = t.rt("main").id;
    t.m.until(&mut t.c, |s| {
        !s.runtime(rt.as_str())
            .unwrap()
            .capabilities
            .iter()
            .any(|c| c == "terminal.view")
    });
    let p = t.open_params("main", json!({"tab_id": tab}), 80, 24);
    assert_eq!(
        code(&t.c.err("terminal.view.open", p)),
        "capability_unavailable"
    );

    // A restarted runtime has a new epoch: the old one is stale.
    let old = t.rt("lite").epoch;
    t.c.ok("fake.restart", json!({"session": "lite"}));
    let rt = t.rt("lite").id;
    t.m.until(&mut t.c, |s| s.runtime(rt.as_str()).unwrap().epoch != old);
    let ltab = t.tab("lite", "1");
    let mut p = t.open_params("lite", json!({"tab_id": ltab}), 80, 24);
    p["runtime_epoch"] = json!(old);
    assert_eq!(code(&t.c.err("terminal.view.open", p)), "target_stale");
}

#[test]
fn input_sequence_and_mode_rules() {
    let env = Env::new();
    let mut t = T::new(&env);
    let tab = t.tab("main", "run");
    let term = t.tab_terminals(&tab)[0].clone();
    let mut s = t.open("main", json!({"tab_id": tab}));
    // Wait for the terminal's full frame (the input gate).
    events_until(&mut t.c, &mut s, "full", |e| e["type"] == "output");
    let vid = only_view(&mut t.c);

    send_ok(&mut t.c, &mut s, Some(&term), bytes_input("echo one\r"));
    // The fake echoes stream input as appended bytes.
    let ps = events_until(&mut t.c, &mut s, "echo", |e| {
        e["type"] == "output" && e["kind"] == "append"
    });
    let app = outputs(&ps)
        .into_iter()
        .find(|e| e["kind"] == "append")
        .unwrap();
    assert_eq!(app["terminal_id"], term.as_str());
    assert_eq!(text_of(&app), "echo one\r\n");

    // seq must be exactly previous + 1; rejected sends do not consume it.
    let mut p = json!({"view_id": s.view_id, "seq": "1", "terminal_id": term,
                       "source_epoch": s.epoch, "input": bytes_input("x")});
    let e = t.c.err("terminal.view.send", p.clone());
    assert_eq!(code(&e), "invalid_input");
    assert_eq!(e["data"]["details"]["expected_seq"], "2");
    p["seq"] = json!("3");
    assert_eq!(
        code(&t.c.err("terminal.view.send", p.clone())),
        "invalid_input"
    );
    p["seq"] = json!("0");
    assert_eq!(
        code(&t.c.err("terminal.view.send", p.clone())),
        "invalid_input"
    );

    // Wrong type for the mode, missing or foreign terminal, wrong epoch:
    // rejected without dispatch.
    let e = send_err(
        &mut t.c,
        &mut s,
        Some(&term),
        json!({"type": "semantic", "events": [{"kind": "text", "text": "x"}]}),
    );
    assert_eq!(code(&e), "invalid_input");
    assert!(
        e["data"]["message"].as_str().unwrap().contains("stream"),
        "{e}"
    );
    let e = send_err(&mut t.c, &mut s, None, bytes_input("x"));
    assert_eq!(code(&e), "invalid_input");
    let other_term = t.tab_terminals(&t.tab("main", "edit"))[0].clone();
    let e = send_err(&mut t.c, &mut s, Some(&other_term), bytes_input("x"));
    assert_eq!(code(&e), "target_stale");
    let e = send_err(&mut t.c, &mut s, Some(&term), json!({"type": "teleport"}));
    assert_eq!(code(&e), "invalid_input");
    let e = send_err(
        &mut t.c,
        &mut s,
        Some(&term),
        json!({"type": "bytes", "data": ""}),
    );
    assert_eq!(code(&e), "invalid_input");
    let e = send_err(
        &mut t.c,
        &mut s,
        None,
        json!({"type": "resize", "cols": 1, "rows": 9}),
    );
    assert_eq!(code(&e), "invalid_input");
    let good_epoch = s.epoch.clone();
    s.epoch = "se_bogus_1".into();
    let e = send_err(&mut t.c, &mut s, Some(&term), bytes_input("x"));
    assert_eq!(code(&e), "target_stale");
    assert_eq!(e["data"]["details"]["source_epoch"], good_epoch.as_str());
    s.epoch = good_epoch;

    // The next valid seq is still 2; automatic, focus, resize, theme pass.
    assert_eq!(s.next_seq, 2);
    send_ok(
        &mut t.c,
        &mut s,
        Some(&term),
        json!({"type": "automatic", "data": b64(b"\x1b[0n")}),
    );
    send_ok(
        &mut t.c,
        &mut s,
        None,
        json!({"type": "focus", "focused": true}),
    );
    send_ok(
        &mut t.c,
        &mut s,
        None,
        json!({"type": "resize", "cols": 100, "rows": 30}),
    );
    send_ok(
        &mut t.c,
        &mut s,
        None,
        json!({"type": "theme", "appearance": "dark", "foreground": "#ffffff", "background": "#000000"}),
    );
    // A backend refusal after admission consumes the seq and is reported.
    t.c.ok(
        "fake.view_input_fail",
        json!({"view_id": vid, "reason": "outcome_unknown"}),
    );
    let e = send_err(&mut t.c, &mut s, Some(&term), bytes_input("y"));
    assert_eq!(code(&e), "outcome_unknown");
    s.next_seq += 1;
    send_ok(&mut t.c, &mut s, Some(&term), bytes_input("z"));

    // Exactly the admitted inputs reached the backend, in order.
    let inputs = t.c.ok("fake.view_inputs", json!({"view_id": vid}));
    let kinds: Vec<&str> = inputs
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["type"].as_str().unwrap())
        .collect();
    assert_eq!(
        kinds,
        ["bytes", "automatic", "focus", "resize", "theme", "bytes"]
    );
    assert_eq!(inputs[0]["text"], "echo one\r");
    assert_eq!(inputs[5]["text"], "z");

    // Pipelined sends are dispatched in order without spurious rejections.
    let ids: Vec<String> = (0..20)
        .map(|i| {
            let id = t.c.send(
                "terminal.view.send",
                json!({"view_id": s.view_id, "seq": (s.next_seq + i).to_string(),
                       "terminal_id": term, "source_epoch": s.epoch,
                       "input": bytes_input(&format!("<{i}>"))}),
            );
            id
        })
        .collect();
    for id in ids {
        let r = t.c.response(&id);
        assert_eq!(r["result"]["state"], "forwarded", "{r}");
    }
    let inputs = t.c.ok("fake.view_inputs", json!({"view_id": vid}));
    let tail: Vec<String> = inputs.as_array().unwrap()[6..]
        .iter()
        .map(|i| i["text"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(tail, (0..20).map(|i| format!("<{i}>")).collect::<Vec<_>>());

    // A rendered view takes semantic input and refuses bytes.
    let ltab = t.tab("lite", "1");
    let lterm = t.tab_terminals(&ltab)[0].clone();
    let mut r = t.open("lite", json!({"tab_id": ltab}));
    events_until(&mut t.c, &mut r, "full", |e| e["type"] == "output");
    let e = send_err(&mut t.c, &mut r, Some(&lterm), bytes_input("x"));
    assert_eq!(code(&e), "invalid_input");
    let e = send_err(
        &mut t.c,
        &mut r,
        Some(&lterm),
        json!({"type": "automatic", "data": b64(b"x")}),
    );
    assert_eq!(code(&e), "invalid_input");
    send_ok(
        &mut t.c,
        &mut r,
        Some(&lterm),
        json!({"type": "semantic", "events": [
            {"kind": "text", "text": "hello"},
            {"kind": "key", "key": "Enter", "modifiers": 0}
        ]}),
    );
    let ps = events_until(&mut t.c, &mut r, "rendered echo", |e| {
        e["type"] == "output" && text_of(e).contains("hello\r\n")
    });
    assert!(outputs(&ps).iter().all(|o| o["kind"] == "full"));
}

#[test]
fn rendered_frames_replace_unsent_ones_for_a_stalled_consumer() {
    let env = Env::new();
    let mut t = T::new(&env);
    let tab = t.tab("lite", "1");
    let term = t.tab_terminals(&tab)[0].clone();
    let mut v = t.open("lite", json!({"tab_id": tab}));
    events_until(&mut t.c, &mut v, "first full", |e| e["type"] == "output");

    // The client stops reading; another connection has 200 frames produced,
    // one per millisecond, so the writer fills the transport and blocks
    // while newer frames keep arriving.
    t.c.pause_reading();
    let mut other = env.bridge();
    hello_machine(&mut other);
    let n = 200;
    flood_and_wait(
        &mut other,
        json!({"session": "lite", "terminal_id": "term-1", "count": n, "size": 60000,
               "marker": "frame", "every_ms": 1}),
    );
    t.c.resume_reading();

    let marker = |e: &Value| -> Option<u64> {
        let text = text_of(e);
        let i = text.rfind("frame-")?;
        text[i + 6..].trim_end().parse().ok()
    };
    let ps = events_until(&mut t.c, &mut v, "the newest frame", |e| {
        e["type"] == "output" && marker(e) == Some(n - 1)
    });
    let outs = outputs(&ps);
    let marks: Vec<u64> = outs.iter().filter_map(marker).collect();
    assert!(outs
        .iter()
        .all(|o| o["kind"] == "full" && o["terminal_id"] == term.as_str()));
    // Stale frames were replaced, never queued: far fewer than 200 arrive,
    // each newer than the one before, and the newest is last.
    eprintln!("{} of {n} frames delivered: {marks:?}", marks.len());
    assert!(
        marks.len() < (n as usize) / 4,
        "{} frames delivered",
        marks.len()
    );
    assert!(marks.windows(2).all(|w| w[0] < w[1]), "{marks:?}");
    assert_eq!(marks.last(), Some(&(n - 1)));
    // Nothing older follows.
    assert!(try_event(&mut t.c, &mut v, Duration::from_millis(300)).is_none());
    let fv = fake_views(&mut other);
    assert!(
        fv["views"][0]["stats"]["fulls_replaced"].as_u64().unwrap() > 100,
        "{fv}"
    );
}

#[test]
fn stream_overflow_discards_backlog_and_continues_with_a_full_frame() {
    let env = Env::new();
    let mut t = T::new(&env);
    let tab = t.tab("main", "run");
    let term = t.tab_terminals(&tab)[0].clone();
    let mut v = t.open("main", json!({"tab_id": tab}));
    events_until(&mut t.c, &mut v, "first full", |e| e["type"] == "output");

    t.c.pause_reading();
    let mut other = env.bridge();
    hello_machine(&mut other);
    // 160 x 64 KiB = 10 MiB, twice what follows a full frame before the
    // per-terminal bound applies (its paint, 4 MiB, then the 1 MiB bound),
    // paced so the writer is blocked on the transport while the backlog grows.
    let n = 160;
    let r = flood_and_wait(
        &mut other,
        json!({"session": "main", "terminal_id": "term-3", "count": n, "size": 65536,
               "marker": "chunk", "every_ms": 2}),
    );
    assert!(r["results"]["overflow"].as_u64().unwrap() >= 1, "{r}");
    t.c.resume_reading();

    let last = format!("chunk-{}\r\n", n - 1);
    let ps = events_until(&mut t.c, &mut v, "the last chunk", |e| {
        e["type"] == "output" && text_of(e).ends_with(&last)
    });
    let outs = outputs(&ps);
    assert!(outs.iter().all(|o| o["terminal_id"] == term.as_str()));
    // After an overflow a full repaint continues the stream.
    let fulls = outs.iter().filter(|o| o["kind"] == "full").count();
    assert!(fulls >= 1, "no full repaint after the overflow");
    assert_eq!(
        markers_first(&outs),
        Some(0),
        "the stream starts where it was"
    );
    // Rebuild what an emulator sees: a full frame starts over, appends
    // extend it. Within each run the chunk markers are consecutive (appended
    // bytes are never dropped or reordered), and the runs only move forward.
    // The first run continues the screen of the full frame read before the
    // flood (empty: nothing was written to the terminal before).
    let mut runs: Vec<Vec<u8>> = vec![Vec::new()];
    let mut appended = 0usize;
    for o in &outs {
        let data = unb64(&o["data"]);
        if o["kind"] == "full" {
            runs.push(data);
        } else {
            assert_eq!(o["kind"], "append");
            appended += data.len();
            runs.last_mut().unwrap().extend(data);
        }
    }
    let markers = |b: &[u8]| -> Vec<u64> {
        let s = String::from_utf8_lossy(b);
        s.match_indices("chunk-")
            .filter_map(|(i, _)| {
                let rest = &s[i + 6..];
                rest[..rest.find("\r\n")?].parse().ok()
            })
            .collect()
    };
    let mut last_seen: Option<u64> = None;
    for run in &runs {
        let ms = markers(run);
        assert!(
            ms.windows(2).all(|w| w[1] == w[0] + 1),
            "gap or reorder: {ms:?}"
        );
        if let (Some(prev), Some(first)) = (last_seen, ms.first()) {
            // A repaint shows the current screen: the discarded backlog is a
            // gap, never a step back.
            assert!(*first > prev, "{prev} then {ms:?}");
        }
        if let Some(l) = ms.last() {
            last_seen = Some(*l);
        }
    }
    assert_eq!(last_seen, Some(n - 1));
    eprintln!(
        "{} run(s) ({} after a repaint), {appended} of {} bytes appended",
        runs.len(),
        runs.len() - 1,
        n * 65536
    );
    // Something was discarded (the backlog), not everything delivered.
    assert!(appended < (n as usize) * 65536, "{appended}");
    let fv = fake_views(&mut other);
    assert!(
        fv["views"][0]["stats"]["stream_overflows"]
            .as_u64()
            .unwrap()
            >= 1,
        "{fv}"
    );
    // Input still works after the repaint.
    send_ok(&mut t.c, &mut v, Some(&term), bytes_input("after\r"));
}

#[test]
fn effects_overflow_closes_the_view_with_a_reason() {
    let env = Env::new();
    let mut t = T::new(&env);
    let tab = t.tab("lite", "1");
    let mut v = t.open("lite", json!({"tab_id": tab}));
    events_until(&mut t.c, &mut v, "first full", |e| e["type"] == "output");
    let vid = only_view(&mut t.c);

    // A few effects arrive in order.
    t.c.ok(
        "fake.effect",
        json!({"view_id": vid, "kind": "bell", "count": 2}),
    );
    t.c.ok(
        "fake.effect",
        json!({"view_id": vid, "kind": "clipboard", "text": "copied"}),
    );
    t.c.ok(
        "fake.effect",
        json!({"view_id": vid, "kind": "title", "text": "vim"}),
    );
    let ps = events_until(&mut t.c, &mut v, "title", |e| e["kind"] == "title");
    let effects: Vec<Value> = ps
        .iter()
        .flat_map(|p| p["events"].as_array().unwrap().clone())
        .filter(|e| e["type"] != "output")
        .collect();
    assert_eq!(
        effects,
        vec![
            json!({"type": "optional", "kind": "bell", "count": 1}),
            json!({"type": "optional", "kind": "bell", "count": 2}),
            json!({"type": "clipboard", "text": "copied"}),
            json!({"type": "optional", "kind": "title", "title": "vim"}),
        ]
    );

    // A stalled client and a burst of effects: the FIFO overflows.
    t.c.pause_reading();
    let mut other = env.bridge();
    hello_machine(&mut other);
    let r = other.ok(
        "fake.effect",
        json!({"view_id": vid, "kind": "clipboard", "text": "x".repeat(2000), "count": 5000}),
    );
    assert_eq!(r["closed"], true);
    let pushed = r["pushed"].as_u64().unwrap();
    assert!(pushed < 5000, "{r}");
    t.c.resume_reading();
    let ps = events_until(&mut t.c, &mut v, "close", |e| e["type"] == "error");
    let last = ps.last().unwrap();
    assert_eq!(last["closed"], true);
    assert_eq!(last["events"][0]["code"], "event_overflow");
    // Every effect that was accepted was delivered, in order, before the close.
    let clips = ps
        .iter()
        .flat_map(|p| p["events"].as_array().unwrap().clone())
        .filter(|e| e["type"] == "clipboard")
        .count() as u64;
    assert!(clips <= pushed && clips > 0, "{clips} of {pushed}");
    // The view is gone on both sides.
    assert!(try_event(&mut t.c, &mut v, Duration::from_millis(300)).is_none());
    let e = send_err(
        &mut t.c,
        &mut v,
        None,
        json!({"type": "focus", "focused": true}),
    );
    assert_eq!(code(&e), "view_not_found");
    wait_for("backend view released", || {
        (fake_views(&mut other)["open"] == 0).then_some(())
    });
}

#[test]
fn reset_gets_a_new_epoch_and_no_input_until_the_new_full_frame() {
    let env = Env::new();
    let mut t = T::new(&env);
    let tab = t.tab("main", "edit");
    let terms = t.tab_terminals(&tab);
    let mut v = t.open("main", json!({"tab_id": tab}));
    events_until(&mut t.c, &mut v, "fulls", |e| {
        e["type"] == "output" && e["terminal_id"] == terms[1].as_str()
    });
    let vid = only_view(&mut t.c);
    send_ok(&mut t.c, &mut v, Some(&terms[0]), bytes_input("before\r"));
    let old_epoch = v.epoch.clone();

    // Simulated native disconnect, held down.
    t.c.ok("fake.view_reset", json!({"view_id": vid, "hold": true}));
    let ps = events_until(&mut t.c, &mut v, "reset", |e| e["type"] == "state");
    let p = ps.last().unwrap();
    assert_eq!(p["reset"], true);
    assert_ne!(v.epoch, old_epoch);
    assert_eq!(
        p["events"][0],
        json!({"type": "state", "connected": false, "code": "native_disconnected"})
    );
    // The old epoch is stale; the new one is not ready; neither consumes a seq.
    let new_epoch = v.epoch.clone();
    v.epoch = old_epoch;
    let e = send_err(&mut t.c, &mut v, Some(&terms[0]), bytes_input("x"));
    assert_eq!(code(&e), "target_stale");
    v.epoch = new_epoch;
    let e = send_err(&mut t.c, &mut v, Some(&terms[0]), bytes_input("x"));
    assert_eq!(code(&e), "native_not_ready");
    let e = send_err(
        &mut t.c,
        &mut v,
        None,
        json!({"type": "focus", "focused": true}),
    );
    assert_eq!(code(&e), "native_not_ready");

    // Reconnect: connected, membership, then a full frame per terminal.
    t.c.ok("fake.view_reconnect", json!({"view_id": vid}));
    let ps = events_until(&mut t.c, &mut v, "new fulls", |e| {
        e["type"] == "output" && e["terminal_id"] == terms[1].as_str()
    });
    let kinds: Vec<String> = ps
        .iter()
        .flat_map(|p| p["events"].as_array().unwrap().clone())
        .map(|e| {
            format!(
                "{}:{}",
                e["type"].as_str().unwrap(),
                e["kind"].as_str().unwrap_or("")
            )
        })
        .collect();
    assert_eq!(
        kinds,
        ["view:", "state:", "output:full", "output:full"],
        "{ps:?}"
    );
    assert!(ps
        .iter()
        .all(|p| p["reset"] == false && p["source_epoch"] == v.epoch.as_str()));
    // The full frame carries the screen from before the reset (state kept
    // natively); input is accepted again and nothing was replayed.
    let outs = outputs(&ps);
    assert!(text_of(&outs[0]).contains("before\r\n"));
    send_ok(&mut t.c, &mut v, Some(&terms[0]), bytes_input("after\r"));
    let inputs = t.c.ok("fake.view_inputs", json!({"view_id": vid}));
    let texts: Vec<&str> = inputs
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["text"].as_str().unwrap())
        .collect();
    assert_eq!(texts, ["before\r", "after\r"]);

    // A backend close ends the view with its reason.
    t.c.ok(
        "fake.view_close",
        json!({"view_id": vid, "code": "native_closed"}),
    );
    let ps = events_until(&mut t.c, &mut v, "closed", |e| e["type"] == "error");
    assert_eq!(ps.last().unwrap()["closed"], true);
    assert_eq!(ps.last().unwrap()["events"][0]["code"], "native_closed");
}

#[test]
fn membership_follows_the_viewed_tab() {
    let env = Env::new();
    let mut t = T::new(&env);
    let tab = t.tab("lite", "1");
    let terms = t.tab_terminals(&tab);
    let mut v = t.open("lite", json!({"tab_id": tab}));
    events_until(&mut t.c, &mut v, "full", |e| e["type"] == "output");

    // Split the viewed pane (as another client would).
    let r = t.c.ok(
        "fake.apply",
        json!({"session": "lite", "kind": "pane.split",
               "input": {"pane_id": "pane-1", "direction": "right", "terminal": {"folder": "/tmp"}}}),
    );
    let ps = events_until(&mut t.c, &mut v, "view with two", |e| {
        e["type"] == "view" && e["terminals"].as_array().unwrap().len() == 2
    });
    let view = ps.last().unwrap()["events"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["type"] == "view")
        .unwrap()
        .clone();
    let ids: Vec<String> = view["terminals"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["terminal_id"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(ids[0], terms[0]);
    let new_term = ids[1].clone();
    // Geometry follows the layout (one cell for the border).
    assert_eq!(view["terminals"][0]["cols"], 40);
    assert_eq!(view["terminals"][1]["cols"], 40);
    // A full frame of the new terminal follows; input to it works at once.
    events_until(&mut t.c, &mut v, "new terminal's frame", |e| {
        e["type"] == "output" && e["terminal_id"] == new_term.as_str()
    });
    send_ok(
        &mut t.c,
        &mut v,
        Some(&new_term),
        json!({"type": "semantic", "events": [{"kind": "text", "text": "new"}]}),
    );
    // The catalog publishes the same public terminal ID.
    t.m.until(&mut t.c, |s| s.terminal(&new_term).is_some());

    // Close the new pane: membership shrinks.
    let new_pane = r["pane_id"].as_str().unwrap();
    t.c.ok(
        "fake.apply",
        json!({"session": "lite", "kind": "pane.close", "input": {"pane_id": new_pane, "terminal": "end"}}),
    );
    events_until(&mut t.c, &mut v, "view with one", |e| {
        e["type"] == "view" && e["terminals"].as_array().unwrap().len() == 1
    });
    let e = send_err(
        &mut t.c,
        &mut v,
        Some(&new_term),
        json!({"type": "semantic", "events": [{"kind": "text", "text": "x"}]}),
    );
    assert_eq!(code(&e), "target_stale");

    // Close the tab: the view ends with target_gone.
    let tid = t.c.ok("fake.world", json!({}))["sessions"]["lite"]["workspaces"][0]["tabs"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    // A second tab keeps the workspace alive.
    t.c.ok(
        "fake.apply",
        json!({"session": "lite", "kind": "tab.create", "input": {"workspace_id": "ws-1"}}),
    );
    t.c.ok(
        "fake.apply",
        json!({"session": "lite", "kind": "tab.close", "input": {"tab_id": tid, "terminals": "end"}}),
    );
    let ps = events_until(&mut t.c, &mut v, "closed", |e| e["type"] == "error");
    let last = ps.last().unwrap();
    assert_eq!(last["closed"], true);
    assert_eq!(last["events"][0]["code"], "target_gone");
    wait_for("released", || {
        (fake_views(&mut t.c)["open"] == 0).then_some(())
    });
}

#[test]
fn catalog_patches_keep_flowing_while_a_view_is_flooded() {
    let env = Env::new();
    let mut t = T::new(&env);
    let tab = t.tab("lite", "1");
    let mut v = t.open("lite", json!({"tab_id": tab}));
    events_until(&mut t.c, &mut v, "full", |e| e["type"] == "output");
    let mut other = env.bridge();
    hello_machine(&mut other);
    // A paced, effectively endless flood of 48 KB frames.
    other.ok(
        "fake.flood",
        json!({"session": "lite", "terminal_id": "term-1", "count": 1_000_000, "size": 48000, "every_ms": 1}),
    );
    // Frames are arriving.
    let mut frames = 0;
    while frames < 20 {
        let n = t.c.next_notification(TIMEOUT).expect("frames");
        if n["method"] == "terminal.view.event" {
            frames += 1;
        }
    }
    let term = t.tab_terminals(&tab)[0].clone();
    let mut worst = Duration::ZERO;
    let mut frames_during = 0;
    for i in 0..10 {
        let title = format!("title-{i}");
        let t0 = Instant::now();
        other.ok(
            "fake.set_terminal",
            json!({"session": "lite", "terminal_id": "term-1", "title": title}),
        );
        // Drain until the patch with this title arrives, counting frames in between.
        let mut between = 0;
        loop {
            let n =
                t.c.next_notification(TIMEOUT)
                    .expect("a patch while frames flow");
            if n["method"] == "terminal.view.event" {
                between += 1;
                continue;
            }
            if n["method"] == "watch.event" {
                let ev: yahui_protocol::catalog::WatchEvent =
                    serde_json::from_value(n["params"].clone()).unwrap();
                t.m.seq += 1;
                if let yahui_protocol::catalog::WatchEventData::CatalogPatch(p) =
                    ev.typed().unwrap()
                {
                    t.m.state.apply_patch(&p).unwrap();
                }
                if t.m.state.terminal(&term).unwrap().title.as_deref() == Some(title.as_str()) {
                    break;
                }
            }
        }
        worst = worst.max(t0.elapsed());
        frames_during += between;
    }
    eprintln!(
        "worst catalog patch latency while flooded: {worst:?} ({frames_during} frames meanwhile)"
    );
    assert!(frames_during > 0, "the view was not flooded");
    assert!(worst < Duration::from_secs(2), "{worst:?}");
    // Commands are answered promptly too.
    let t0 = Instant::now();
    t.c.ok("catalog.get", json!({"machine_id": t.machine}));
    assert!(t0.elapsed() < Duration::from_secs(2));
    t.c.ok("terminal.view.close", json!({"view_id": v.view_id}));
}

#[test]
fn closing_the_connection_closes_its_views() {
    let env = Env::new();
    let mut t = T::new(&env);
    let mut watcher = env.bridge();
    hello_machine(&mut watcher);
    for (session, label) in [("main", "edit"), ("main", "run"), ("lite", "1")] {
        let tab = t.tab(session, label);
        t.open(session, json!({"tab_id": tab}));
    }
    assert_eq!(fake_views(&mut watcher)["open"], 3);
    drop(t);
    wait_for("views closed with the connection", || {
        (fake_views(&mut watcher)["open"] == 0).then_some(())
    });
    assert_eq!(fake_views(&mut watcher)["opened"], 3);
}
