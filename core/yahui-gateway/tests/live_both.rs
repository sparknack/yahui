//! A real Herdr and a real herdr-core behind ONE source daemon
//! (`yahui-gateway source --backend herdr --backend herdr-core`).
//!
//! Ignored unless both `HERDR_BIN` (Herdr v0.9.5) and `HC_BIN` (hc 0.1.21)
//! are set:
//!
//! ```text
//! HERDR_BIN=/path/to/herdr HC_BIN=/path/to/herdr-core \
//!   cargo test -p yahui-gateway --test live_both -- --include-ignored
//! ```
//!
//! Checks: both runtimes are live under one machine; a command to each
//! reaches only its own backend; a rendered view of a Herdr tab and a stream
//! view of a herdr-core terminal both take input and show its output.

mod common;
#[path = "../../yahui-backend-core/tests/common/mod.rs"]
mod core_live;
#[path = "../../yahui-backend-herdr/tests/common/mod.rs"]
mod herdr_live;

use base64::Engine as _;
use common::{hello_machine, submit, wait_for, Client, Env, Mirror};
use serde_json::{json, Value};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const SKIP: &str = "set HERDR_BIN and HC_BIN to run";

struct Daemon(Child);

impl Drop for Daemon {
    fn drop(&mut self) {
        // SAFETY: plain signal to our own child.
        unsafe { libc::kill(self.0.id() as i32, libc::SIGTERM) };
        let _ = self.0.wait();
    }
}

fn b64d(v: &Value) -> Vec<u8> {
    base64::engine::general_purpose::STANDARD
        .decode(v.as_str().unwrap_or(""))
        .unwrap()
}

/// Waits for `terminal.view.event`s of `view_id` until the bytes of `terminal`
/// (full frames replace, appends accumulate) contain `text`. Returns the
/// latest source epoch seen.
fn wait_output(c: &mut Client, view_id: &str, terminal: &str, text: &str, epoch: &mut String) {
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut screen: Vec<u8> = Vec::new();
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let n = c
            .try_notification_where(left, |n| {
                n["method"] == "terminal.view.event" && n["params"]["view_id"] == view_id
            })
            .unwrap_or_else(|| {
                panic!(
                    "no output with {text:?} on {terminal}; have {:?}",
                    String::from_utf8_lossy(&screen)
                )
            });
        if let Some(e) = n["params"]["source_epoch"].as_str() {
            *epoch = e.to_owned();
        }
        for e in n["params"]["events"].as_array().unwrap() {
            if e["type"] == "output" && e["terminal_id"] == terminal {
                if e["kind"] == "append" {
                    screen.extend(b64d(&e["data"]));
                } else {
                    screen = b64d(&e["data"]);
                }
            }
        }
        if String::from_utf8_lossy(&screen).contains(text) {
            return;
        }
    }
}

#[test]
#[ignore = "set HERDR_BIN and HC_BIN to run"]
fn herdr_and_herdr_core_behind_one_source() {
    if std::env::var_os("HERDR_BIN").is_none() || std::env::var_os("HC_BIN").is_none() {
        eprintln!("{SKIP}");
        return;
    }
    let h = herdr_live::Herdr::started();
    let core = core_live::Core::started();

    let mut env = Env::new();
    let root = env.root.clone();
    env.state = root.join("state");
    env.cache = root.join("cache");
    env.socket = root.join("run/source.sock");
    let log = std::fs::File::create(root.join("source.log")).unwrap();
    let _daemon = Daemon(
        Command::new(common::BIN)
            .args(["source", "--state-dir"])
            .arg(&env.state)
            .arg("--cache-dir")
            .arg(&env.cache)
            .arg("--socket")
            .arg(&env.socket)
            .args(["--backend", "herdr", "--backend", "herdr-core"])
            .args(["--core-session", core_live::SESSION, "--log-level", "debug"])
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", root.join("home"))
            .env("XDG_CONFIG_HOME", h.config_home())
            .env("XDG_STATE_HOME", root.join("xdg-state"))
            .env("XDG_CACHE_HOME", root.join("xdg-cache"))
            .env("XDG_RUNTIME_DIR", root.join("xdg-run"))
            .env("HC_SOCKET", &core.socket)
            .current_dir(&root)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(log)
            .spawn()
            .unwrap(),
    );
    let sock = env.socket.clone();
    wait_for("the source socket", || {
        std::os::unix::net::UnixStream::connect(&sock).ok()
    });
    let mut c = env.connect();
    let machine = hello_machine(&mut c);
    let mut m = Mirror::watch(&mut c, &machine);
    m.until(&mut c, |s| {
        let live = |b: &str| {
            s.runtimes().any(|r| {
                r.backend.as_str() == b && r.freshness == yahui_protocol::catalog::Freshness::Live
            })
        };
        live("herdr") && live("herdr-core")
    });
    let rt = |m: &Mirror, b: &str| {
        m.state
            .runtimes()
            .find(|r| r.backend.as_str() == b)
            .unwrap()
            .clone()
    };
    let (hr, cr) = (rt(&m, "herdr"), rt(&m, "herdr-core"));
    assert_ne!(hr.id, cr.id);
    assert_eq!(hr.machine_id, cr.machine_id);
    // One machine, one home: the HOME both backends run with.
    assert_eq!(m.state.home(), root.join("home").to_str());

    // A command to each runtime reaches only its own backend.
    let rec = submit(
        &mut c,
        &machine,
        &hr,
        "workspace.create",
        json!({"folder": h.work(), "label": "lb-herdr"}),
    );
    assert_eq!(rec["state"], "submitted", "{rec}");
    let h_tab = rec["result"]["tab_id"].as_str().unwrap().to_owned();
    let rec = submit(
        &mut c,
        &machine,
        &cr,
        "workspace.create",
        json!({"folder": core.work(), "label": "lb-core"}),
    );
    assert_eq!(rec["state"], "submitted", "{rec}");
    let c_term = rec["result"]["terminal_id"].as_str().unwrap().to_owned();
    m.until(&mut c, |s| {
        s.workspaces()
            .any(|w| w.label == "lb-herdr" && w.runtime_id == hr.id)
            && s.workspaces()
                .any(|w| w.label == "lb-core" && w.runtime_id == cr.id)
    });
    let hs = h.snapshot().to_string();
    assert!(hs.contains("lb-herdr") && !hs.contains("lb-core"), "{hs}");
    let (doc, _) = core.doc();
    let ds = doc.to_string();
    assert!(ds.contains("lb-core") && !ds.contains("lb-herdr"), "{ds}");

    // A rendered view of the Herdr tab and a stream view of the core terminal.
    let open = |c: &mut Client, epoch: &str, target: Value| -> Value {
        let mut p = json!({"machine_id": machine, "runtime_epoch": epoch, "cols": 80, "rows": 24, "theme": {"appearance": "light", "foreground": "#24292f", "background": "#ffffff"}});
        for (k, v) in target.as_object().unwrap() {
            p[k] = v.clone();
        }
        c.ok("terminal.view.open", p)
    };
    let hv = open(&mut c, &hr.epoch, json!({"tab_id": h_tab}));
    assert_eq!(hv["mode"], "rendered", "{hv}");
    let cv = open(&mut c, &cr.epoch, json!({"terminal_id": c_term}));
    assert_eq!(cv["mode"], "stream", "{cv}");
    let h_view = hv["view_id"].as_str().unwrap().to_owned();
    let c_view = cv["view_id"].as_str().unwrap().to_owned();
    let h_term = m
        .state
        .panes()
        .find(|p| p.tab_id.as_str() == h_tab)
        .and_then(|p| p.content.terminal_id().map(|t| t.0.clone()))
        .unwrap();

    let mut h_epoch = hv["source_epoch"].as_str().unwrap_or("").to_owned();
    // The first frame of the terminal: input is accepted from then on.
    wait_output(&mut c, &h_view, &h_term, "", &mut h_epoch);
    let r = c.ok(
        "terminal.view.send",
        json!({"view_id": h_view, "seq": "1", "terminal_id": h_term, "source_epoch": h_epoch,
               "input": {"type": "semantic", "events": [
                   {"kind": "text", "text": "echo live-h-$((1+1))"},
                   {"kind": "key", "key": "Enter", "modifiers": 0}]}}),
    );
    assert_eq!(r["state"], "forwarded", "{r}");
    wait_output(&mut c, &h_view, &h_term, "live-h-2", &mut h_epoch);

    let mut c_epoch = cv["source_epoch"].as_str().unwrap_or("").to_owned();
    wait_output(&mut c, &c_view, &c_term, "", &mut c_epoch);
    let data = base64::engine::general_purpose::STANDARD.encode(b"echo live-c-$((2+2))\r");
    let r = c.ok(
        "terminal.view.send",
        json!({"view_id": c_view, "seq": "1", "terminal_id": c_term, "source_epoch": c_epoch,
               "input": {"type": "bytes", "data": data}}),
    );
    assert_eq!(r["state"], "forwarded", "{r}");
    wait_output(&mut c, &c_view, &c_term, "live-c-4", &mut c_epoch);

    for s in [&h_view, &c_view] {
        c.ok("terminal.view.close", json!({"view_id": s}));
    }
    m.assert_matches_get(&mut c);
}
