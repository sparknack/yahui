//! End to end with a real Herdr: a private Herdr server, a source with the
//! Herdr backend behind a real hub, and `yahui term script` driving a shell
//! and vim over one rendered view. Ignored unless `HERDR_BIN` names a
//! herdr v0.9.5 binary:
//!
//! `HERDR_BIN=… cargo test -p yahui-cli --test live_herdr -- --include-ignored`

#[path = "../../yahui-hub/tests/common/mod.rs"]
mod common;

use common::*;
use serde_json::Value;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

const YAHUI: &str = env!("CARGO_BIN_EXE_yahui");

/// A Herdr server in a private home (short /tmp path: socket paths are
/// length-limited), started detached like `herdr` does itself.
struct Herdr {
    dir: tempfile::TempDir,
    child: Option<Child>,
}

impl Herdr {
    fn start() -> Herdr {
        let bin = std::env::var("HERDR_BIN").expect("set HERDR_BIN");
        let dir = tempfile::Builder::new()
            .prefix("yhh")
            .tempdir_in("/tmp")
            .unwrap();
        // The real path: on macOS /tmp is a symlink to /private/tmp, and Herdr,
        // hc and git report folders resolved.
        let home = dir.path().canonicalize().unwrap();
        for sub in [".config", ".state", ".data", ".cache", "run", "work"] {
            std::fs::create_dir_all(home.join(sub)).unwrap();
        }
        let rc = "PS1='$ '\nPROMPT_COMMAND=\nHISTFILE=/dev/null\n";
        std::fs::write(home.join(".bashrc"), rc).unwrap();
        std::fs::write(home.join(".bash_profile"), ". ~/.bashrc\n").unwrap();
        let log = std::fs::File::create(home.join("herdr.log")).unwrap();
        let mut cmd = Command::new(bin);
        cmd.arg("server")
            .current_dir(&home)
            .env_clear()
            .env("HOME", &home)
            .env(
                "USER",
                std::env::var("USER").unwrap_or_else(|_| "test".into()),
            )
            .env("PATH", std::env::var("PATH").unwrap_or_default())
            .env("SHELL", "/bin/bash")
            .env("LANG", "C.UTF-8")
            .env("TERM", "xterm-256color")
            .env("XDG_CONFIG_HOME", home.join(".config"))
            .env("XDG_STATE_HOME", home.join(".state"))
            .env("XDG_DATA_HOME", home.join(".data"))
            .env("XDG_CACHE_HOME", home.join(".cache"))
            .env("XDG_RUNTIME_DIR", home.join("run"))
            .stdin(Stdio::null())
            .stdout(log.try_clone().unwrap())
            .stderr(log);
        // SAFETY: setsid is async-signal-safe and touches no Rust state.
        unsafe {
            cmd.pre_exec(|| {
                if libc::setsid() < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let mut child = cmd.spawn().unwrap();
        let sock = home.join(".config/herdr/herdr-client.sock");
        let deadline = Instant::now() + TIMEOUT;
        while !sock.exists() || !home.join(".config/herdr/herdr.sock").exists() {
            if let Some(st) = child.try_wait().unwrap() {
                panic!("herdr exited early: {st}");
            }
            assert!(Instant::now() < deadline, "herdr did not start");
            std::thread::sleep(Duration::from_millis(50));
        }
        Herdr {
            dir,
            child: Some(child),
        }
    }

    fn home(&self) -> &Path {
        self.dir.path()
    }

    fn work(&self) -> PathBuf {
        self.home().join("work")
    }
}

impl Drop for Herdr {
    fn drop(&mut self) {
        if let Some(mut c) = self.child.take() {
            // The server runs in its own session; end it and its panes.
            // SAFETY: signals to the process group we started.
            unsafe { libc::kill(-(c.id() as i32), libc::SIGTERM) };
            let deadline = Instant::now() + Duration::from_secs(10);
            while c.try_wait().unwrap().is_none() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(20));
            }
            unsafe { libc::kill(-(c.id() as i32), libc::SIGKILL) };
            let _ = c.wait();
        }
    }
}

fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// The bridge command of a source with the Herdr backend (the bridge starts
/// the daemon), in a private state directory under `root`.
fn herdr_bridge(root: &Path, herdr: &Herdr) -> (Vec<String>, PathBuf) {
    let dir = root.join("src-herdr");
    std::fs::create_dir_all(dir.join("home")).unwrap();
    let args = [
        "bridge",
        "--state-dir",
        dir.join("state").to_str().unwrap(),
        "--cache-dir",
        dir.join("cache").to_str().unwrap(),
        "--socket",
        dir.join("run/s.sock").to_str().unwrap(),
        "--backend",
        "herdr",
        "--log-level",
        "debug",
    ]
    .iter()
    .map(|a| sh_quote(a))
    .collect::<Vec<_>>()
    .join(" ");
    let env = [
        ("PATH", std::env::var("PATH").unwrap_or_default()),
        ("HOME", dir.join("home").display().to_string()),
        (
            "XDG_CONFIG_HOME",
            herdr.home().join(".config").display().to_string(),
        ),
        (
            "XDG_STATE_HOME",
            dir.join("xdg-state").display().to_string(),
        ),
        (
            "XDG_CACHE_HOME",
            dir.join("xdg-cache").display().to_string(),
        ),
        ("XDG_RUNTIME_DIR", dir.join("xdg-run").display().to_string()),
    ]
    .iter()
    .map(|(k, v)| format!("{k}={}", sh_quote(v)))
    .collect::<Vec<_>>()
    .join(" ");
    (
        vec![
            "sh".into(),
            "-c".into(),
            format!(
                "exec env -i {env} {} {args}",
                sh_quote(gateway().to_str().unwrap())
            ),
        ],
        dir.join("state"),
    )
}

fn yahui(hubs: &Path, args: &[&str]) -> Output {
    Command::new(YAHUI)
        .arg("--hubs")
        .arg(hubs)
        .args(["--timeout", "30"])
        .args(args)
        .output()
        .unwrap()
}

fn last_json(o: &Output) -> Value {
    let text = String::from_utf8_lossy(&o.stdout);
    let line = text.lines().last().unwrap_or_else(|| {
        panic!(
            "no output ({}): {}",
            o.status,
            String::from_utf8_lossy(&o.stderr)
        )
    });
    serde_json::from_str(line).unwrap()
}

fn ok(o: Output) -> Value {
    let v = last_json(&o);
    assert!(
        o.status.success(),
        "yahui failed ({}): {}\n{v}",
        o.status,
        String::from_utf8_lossy(&o.stderr)
    );
    v
}

#[test]
#[ignore = "set HERDR_BIN to a herdr v0.9.5 binary to run"]
fn script_runs_a_shell_command_and_edits_a_file_with_vim() {
    let herdr = Herdr::start();
    let w = World::new();
    let (bridge, state) = herdr_bridge(w.root(), &herdr);
    let placeholder = w.source("unused");
    let mut hub = w.hub("HH", &placeholder, &[]);
    hub.local_bridge = bridge;
    hub.local_label = "live".into();
    let hub = hub.start();
    let hubs = w.root().join("invites.json");
    std::fs::write(
        &hubs,
        serde_json::to_string(&vec![hub.device("cli", "control")]).unwrap(),
    )
    .unwrap();
    // The source daemon the bridge started is not our child: stop it at the end.
    struct Daemon(PathBuf);
    impl Drop for Daemon {
        fn drop(&mut self) {
            if let Some(pid) = std::fs::read_to_string(self.0.join("lock"))
                .ok()
                .and_then(|s| s.trim().parse::<i32>().ok())
            {
                if alive(pid) {
                    // SAFETY: a process this test started.
                    unsafe { libc::kill(pid, libc::SIGKILL) };
                }
            }
        }
    }
    let _daemon = Daemon(state);

    // A workspace to work in, created through Yahui.
    let file = herdr.work().join("edit.txt");
    std::fs::write(&file, "first line\nsecond line\n").unwrap();
    let input = serde_json::json!({"folder": herdr.work(), "label": "live-ws"}).to_string();
    let rec = ok(yahui(
        &hubs,
        &["cmd", "live", "workspace.create", "--input", &input],
    ));
    assert_eq!(rec["state"], "submitted", "{rec}");
    let tab = rec["result"]["tab_id"]
        .as_str()
        .unwrap_or_else(|| panic!("no tab in {rec}"))
        .to_owned();

    let script = w.root().join("vim.txt");
    std::fs::write(
        &script,
        "# a one-shot command (wait for its output, not for the typed line)\n\
         type echo yahui-$((6*7))\\n\n\
         wait-text yahui-42\n\
         # vim with a status-line marker it redraws after any resize\n\
         type vim -u NONE -N -n -c 'set laststatus=2 statusline=YAHUI-VIM-%f' edit.txt\\n\n\
         wait-text YAHUI-VIM-edit.txt\n\
         wait-text second line\n\
         key down\n\
         type A appended XYZ\n\
         wait-text second line appended XYZ\n\
         key ctrl-w\n\
         type Q\n\
         wait-text second line appended Q\n\
         key esc\n\
         type :wq\\n\n\
         # input typed while vim exits may be flushed: wait until it is gone\n\
         wait-absent YAHUI-VIM-edit.txt\n\
         type echo done-$((1+1))\\n\n\
         wait-text done-2\n\
         expect-absent YAHUI-VIM-edit.txt\n\
         screen\n",
    )
    .unwrap();
    let v = ok(yahui(
        &hubs,
        &[
            "term",
            "script",
            "live",
            "--tab",
            &tab,
            "--cols",
            "100",
            "--rows",
            "30",
            script.to_str().unwrap(),
        ],
    ));
    assert_eq!(v["mode"], "rendered", "{v}");
    let text = std::fs::read_to_string(&file).unwrap();
    assert_eq!(text, "first line\nsecond line appended Q\n");
}
