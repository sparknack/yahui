//! Typing into a terminal's program through herdr-core's agent input
//! (`terminal.send`, `terminal.keys`), against a real core. Ignored by
//! default:
//!
//!   HC_BIN=/path/to/hc cargo test -p yahui-backend-core --test live_input -- --include-ignored
//!
//! Real: herdr-core (paste encoding, bracketed mode from the program's own
//! output, Enter after its pause, key encoding) and the backend's
//! `input::deliver`. Simulated: the program (a script in raw mode that
//! turns bracketed paste on and logs every byte it reads). A bound agent is
//! not involved: herdr-core detects no agents.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use serde_json::json;
use yahui_source::backend::AgentInput;

static NEXT: AtomicUsize = AtomicUsize::new(0);

const PROGRAM: &str = r#"
import os, sys, tty, json
log = sys.argv[1]
tty.setraw(0)
os.write(1, b'\x1b[?2004hready> ')
with open(log, 'a') as f:
    f.write(json.dumps({'ready': True}) + '\n')
while True:
    data = os.read(0, 65536)
    if not data:
        break
    with open(log, 'a') as f:
        f.write(json.dumps({'bytes': data.decode('utf-8', 'replace')}) + '\n')
"#;

struct Core {
    root: PathBuf,
    socket: PathBuf,
}

fn hc_bin() -> PathBuf {
    PathBuf::from(std::env::var_os("HC_BIN").expect("set HC_BIN to a built hc binary"))
}

impl Core {
    fn start() -> Core {
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let root = PathBuf::from(format!("/tmp/ybi{}x{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for dir in ["home", "state", "config", "run"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        let root = root.canonicalize().unwrap();
        let core = Core { socket: root.join("run/c.sock"), root };
        let out = core.hc(&["server", "start"]);
        assert!(out.status.success(), "server start: {}", String::from_utf8_lossy(&out.stderr));
        core
    }

    fn hc(&self, args: &[&str]) -> std::process::Output {
        std::process::Command::new(hc_bin())
            .args(args)
            .current_dir(self.root.join("home"))
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", self.root.join("home"))
            .env("XDG_STATE_HOME", self.root.join("state"))
            .env("XDG_CONFIG_HOME", self.root.join("config"))
            .env("XDG_RUNTIME_DIR", self.root.join("run"))
            .env("HC_SESSION", "t")
            .env("HC_SOCKET", &self.socket)
            .output()
            .unwrap()
    }
}

impl Drop for Core {
    fn drop(&mut self) {
        let _ = self.hc(&["server", "stop"]);
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn received(log: &std::path::Path) -> String {
    std::fs::read_to_string(log)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter_map(|v| v["bytes"].as_str().map(str::to_owned))
        .collect()
}

fn wait(what: &str, mut f: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !f() {
        assert!(Instant::now() < deadline, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a built hc (HC_BIN)"]
async fn a_prompt_is_pasted_and_submitted_and_a_key_pressed() {
    let core = Core::start();
    let script = core.root.join("program.py");
    std::fs::write(&script, PROGRAM).unwrap();
    let log = core.root.join("received.jsonl");
    let b = hc_backend::Backend::connect(hc_backend::Config {
        socket: Some(core.socket.clone()),
        home: core.root.join("home"),
        ..hc_backend::Config::default()
    })
    .await
    .expect("connect");
    let c = b.client().unwrap();
    let r = c
        .call_raw(
            "terminal.run",
            json!({"argv": ["python3", script.to_str().unwrap(), log.to_str().unwrap()], "cwd": core.root.join("home")}),
        )
        .await
        .unwrap();
    let address = r["address"].as_str().unwrap().to_owned();
    wait("program ready", || std::fs::read_to_string(&log).is_ok_and(|s| s.contains("ready")));
    // The core reads the program's bracketed-paste switch from its output.
    tokio::time::sleep(Duration::from_millis(300)).await;

    let text = "first line\nsecond · 中文 ü\n\tend";
    yahui_backend_core::input::deliver(Some(b.clone()), &address, AgentInput::Prompt { text: text.into(), submit_key: "enter" })
        .await
        .expect("delivered");
    let want = format!("\x1b[200~{text}\x1b[201~\r");
    wait("the paste and Enter", || received(&log) == want);

    yahui_backend_core::input::deliver(Some(b.clone()), &address, AgentInput::Key { key: "esc" }).await.expect("key");
    wait("esc", || received(&log) == format!("{want}\x1b"));

    // A finished terminal refuses: nothing typed.
    let _ = c.call_raw("terminal.kill", json!({"terminal": address})).await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let e = yahui_backend_core::input::deliver(Some(b.clone()), &address, AgentInput::Key { key: "esc" }).await.unwrap_err();
    assert_eq!(e.code.as_str(), "binding_changed", "{e:?}");
    b.shutdown().await;
}
