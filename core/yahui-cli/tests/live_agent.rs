//! End to end, the agent read path: a private Herdr server, a source with
//! the Herdr backend behind a real hub, a read-only device, and `yahui agent`
//! following a conversation while it grows.
//!
//! What is real: Herdr (detects the agent from the pane's foreground process
//! and reports the pane's shell and foreground processes through
//! `pane.process_info`), the source (binding proof through `/proc` and the
//! agent's per-process record, the session-file reader, the watch), the hub
//! (routing, read permission), the client library and the CLI.
//!
//! What is simulated: the agent. No model API is reachable here, so a small
//! script named `claude` (run by python3; Herdr names it from its argv)
//! plays Claude Code's observable side: it writes the per-process record
//! `<config>/sessions/<pid>.json` (pid, start time, PID domain, session id)
//! at start, prints a prompt, and for every line typed into it appends
//! records in the documented transcript format (a prompt, a tool call and
//! its result, an answer) to `<config>/projects/<dir>/<session>.jsonl`.
//!
//! The sending test (`prompts_and_stops_typed_into_a_terminal_agent_with_receipts`)
//! runs a TUI-like script instead ([`FAKE_TUI`]): raw terminal input with
//! bracketed paste on, Enter submits, Esc stops a turn it is running; it
//! logs what it received. Real there: Herdr's `agent.prompt` and
//! `agent.send_keys` (its paste encoding, the 300 ms gap, Enter, its
//! status detection from the window title), the source's admission, fresh
//! binding proof, write gate and journal, the hub's permission check, the
//! client's outbox and the CLI. Simulated: the agent's input box and its
//! records; the cut delivery is a test-only wait in the source
//! (`YAHUI_TEST_AGENT_INPUT_DELAY_MS`) during which the source is killed.
//!
//! `HERDR_BIN=… cargo test -p yahui-cli --test live_agent -- --include-ignored`

#[path = "../../yahui-hub/tests/common/mod.rs"]
mod common;

use common::*;
use serde_json::Value;
use std::io::{BufRead, BufReader};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

const YAHUI: &str = env!("CARGO_BIN_EXE_yahui");

/// The tests each start a Herdr server, a hub and a source; run them one at
/// a time so their start-up timeouts do not compete.
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

const FAKE_AGENT: &str = r#"
import json, os, sys, time, uuid
config = sys.argv[1]
pid = os.getpid()
if os.path.exists('/proc/self/stat'):
    stat = open('/proc/self/stat').read()
    start = stat[stat.rindex(')') + 2:].split()[19]
    domain = 'linux:%s:%s' % (open('/etc/machine-id').read().strip(), os.readlink('/proc/self/ns/pid'))
else:
    # macOS: what the binding reads there (`ps lstart` in UTC; domain "darwin").
    import subprocess
    start = ' '.join(subprocess.run(['/bin/ps', '-p', str(pid), '-o', 'lstart='], capture_output=True, text=True,
                                    env={'LC_ALL': 'C', 'TZ': 'UTC'}).stdout.split())
    domain = 'darwin'
sid = str(uuid.uuid4())
cwd = os.getcwd()
os.makedirs(os.path.join(config, 'sessions'), exist_ok=True)
rec = {'pid': pid, 'sessionId': sid, 'cwd': cwd, 'startedAt': int(time.time() * 1000), 'procStart': start,
       'version': '0.0.0-fake', 'kind': 'interactive', 'entrypoint': 'cli', 'pidDomain': domain,
       'status': 'idle'}
with open(os.path.join(config, 'sessions', '%d.json' % pid), 'w') as f:
    json.dump(rec, f)
proj = os.path.join(config, 'projects', ''.join(c if c.isalnum() else '-' for c in cwd))
os.makedirs(proj, exist_ok=True)
path = os.path.join(proj, sid + '.jsonl')
last = None
n = 0
def write(r):
    global last
    r.update({'uuid': str(uuid.uuid4()), 'parentUuid': last, 'sessionId': sid, 'cwd': cwd, 'version': '0.0.0-fake',
              'timestamp': time.strftime('%Y-%m-%dT%H:%M:%S.000Z', time.gmtime()), 'isSidechain': False, 'userType': 'external'})
    last = r['uuid']
    with open(path, 'a') as f:
        f.write(json.dumps(r) + '\n')
print('fake-agent ready', flush=True)
while True:
    sys.stdout.write('> '); sys.stdout.flush()
    line = sys.stdin.readline()
    if not line or line.strip() == 'exit':
        break
    n += 1
    write({'type': 'user', 'origin': {'kind': 'human'}, 'message': {'role': 'user', 'content': line.strip()}})
    write({'type': 'assistant', 'message': {'id': 'm%d' % n, 'role': 'assistant', 'model': 'fake-model', 'stop_reason': 'tool_use',
           'content': [{'type': 'tool_use', 'id': 'toolu_%d' % n, 'name': 'Bash', 'input': {'command': 'echo %d' % n, 'description': 'Echo'}}]}})
    write({'type': 'user', 'message': {'role': 'user', 'content': [{'type': 'tool_result', 'tool_use_id': 'toolu_%d' % n, 'content': str(n), 'is_error': False}]},
           'toolUseResult': {'stdout': str(n), 'stderr': '', 'interrupted': False, 'isImage': False}})
    write({'type': 'assistant', 'message': {'id': 'a%d' % n, 'role': 'assistant', 'model': 'fake-model', 'stop_reason': 'end_turn',
           'content': [{'type': 'text', 'text': 'answer %d' % n}]}})
    print('fake: answered %d' % n, flush=True)
"#;

struct Herdr {
    dir: tempfile::TempDir,
    child: Option<Child>,
}

impl Herdr {
    fn start() -> Herdr {
        let bin = std::env::var("HERDR_BIN").expect("set HERDR_BIN");
        let dir = tempfile::Builder::new().prefix("yha").tempdir_in("/tmp").unwrap();
        let home = dir.path().canonicalize().unwrap();
        for sub in [".config", ".state", ".data", ".cache", "run", "work"] {
            std::fs::create_dir_all(home.join(sub)).unwrap();
        }
        std::fs::write(home.join(".bashrc"), "PS1='$ '\nPROMPT_COMMAND=\nHISTFILE=/dev/null\n").unwrap();
        std::fs::write(home.join(".bash_profile"), ". ~/.bashrc\n").unwrap();
        let log = std::fs::File::create(home.join("herdr.log")).unwrap();
        let mut cmd = Command::new(bin);
        cmd.arg("server")
            .current_dir(&home)
            .env_clear()
            .env("HOME", &home)
            .env("USER", std::env::var("USER").unwrap_or_else(|_| "test".into()))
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
        let deadline = Instant::now() + TIMEOUT;
        while !home.join(".config/herdr/herdr-client.sock").exists() || !home.join(".config/herdr/herdr.sock").exists() {
            if let Some(st) = child.try_wait().unwrap() {
                panic!("herdr exited early: {st}");
            }
            assert!(Instant::now() < deadline, "herdr did not start");
            std::thread::sleep(Duration::from_millis(50));
        }
        Herdr { dir, child: Some(child) }
    }

    fn home(&self) -> &Path {
        self.dir.path()
    }
}

impl Drop for Herdr {
    fn drop(&mut self) {
        if let Some(mut c) = self.child.take() {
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

/// The bridge command of a source with the Herdr backend whose agents keep
/// their Claude Code files in `config`.
fn herdr_bridge(root: &Path, herdr: &Herdr, config: &Path) -> (Vec<String>, PathBuf) {
    herdr_bridge_env(root, herdr, config, &[])
}

/// [`herdr_bridge`] with more environment for the source.
fn herdr_bridge_env(root: &Path, herdr: &Herdr, config: &Path, extra: &[(&str, &str)]) -> (Vec<String>, PathBuf) {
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
        ("CLAUDE_CONFIG_DIR", config.display().to_string()),
        ("XDG_CONFIG_HOME", herdr.home().join(".config").display().to_string()),
        ("XDG_STATE_HOME", dir.join("xdg-state").display().to_string()),
        ("XDG_CACHE_HOME", dir.join("xdg-cache").display().to_string()),
        ("XDG_RUNTIME_DIR", dir.join("xdg-run").display().to_string()),
    ]
    .into_iter()
    .chain(extra.iter().map(|(k, v)| (*k, v.to_string())))
    .collect::<Vec<_>>()
    .iter()
    .map(|(k, v)| format!("{k}={}", sh_quote(v)))
    .collect::<Vec<_>>()
    .join(" ");
    (
        vec!["sh".into(), "-c".into(), format!("exec env -i {env} {} {args}", sh_quote(gateway().to_str().unwrap()))],
        dir.join("state"),
    )
}

fn yahui(hubs: &Path, args: &[&str]) -> Output {
    yahui_t(hubs, 30, args)
}

fn yahui_t(hubs: &Path, timeout: u64, args: &[&str]) -> Output {
    Command::new(YAHUI).arg("--hubs").arg(hubs).args(["--timeout", &timeout.to_string()]).args(args).output().unwrap()
}

fn json_lines(o: &Output) -> Vec<Value> {
    assert!(o.status.success(), "yahui failed ({}): {}", o.status, String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
}

fn kinds(items: &Value) -> Vec<String> {
    items.as_array().unwrap().iter().map(|i| i["kind"].as_str().unwrap().to_owned()).collect()
}

#[test]
#[ignore = "set HERDR_BIN to a herdr v0.9.5 binary to run"]
fn a_terminal_agent_conversation_reaches_a_read_only_client_and_follows_its_growth() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let herdr = Herdr::start();
    let w = World::new();
    let config = w.root().join("claude-config");
    std::fs::create_dir_all(&config).unwrap();
    let agent_dir = w.root().join("bin");
    std::fs::create_dir_all(&agent_dir).unwrap();
    let agent = agent_dir.join("claude");
    std::fs::write(&agent, FAKE_AGENT).unwrap();
    let (bridge, state) = herdr_bridge(w.root(), &herdr, &config);
    let placeholder = w.source("unused");
    let mut hub = w.hub("HA", &placeholder, &[]);
    hub.local_bridge = bridge;
    hub.local_label = "live".into();
    let hub = hub.start();
    let control = w.root().join("control.json");
    std::fs::write(&control, serde_json::to_string(&vec![hub.device("cli", "control")]).unwrap()).unwrap();
    let reader = w.root().join("reader.json");
    std::fs::write(&reader, serde_json::to_string(&vec![hub.device("phone", "read")]).unwrap()).unwrap();
    struct Daemon(PathBuf);
    impl Drop for Daemon {
        fn drop(&mut self) {
            if let Some(pid) = std::fs::read_to_string(self.0.join("lock")).ok().and_then(|s| s.trim().parse::<i32>().ok()) {
                if alive(pid) {
                    // SAFETY: a process this test started.
                    unsafe { libc::kill(pid, libc::SIGKILL) };
                }
            }
        }
    }
    let _daemon = Daemon(state);

    // A workspace whose shell starts the (simulated) agent.
    let work = herdr.home().join("work");
    let input = serde_json::json!({"folder": work, "label": "agent-ws"}).to_string();
    let rec = json_lines(&yahui(&control, &["cmd", "live", "workspace.create", "--input", &input])).pop().unwrap();
    let tab = rec["result"]["tab_id"].as_str().unwrap().to_owned();
    let script = w.root().join("start.txt");
    std::fs::write(
        &script,
        format!(
            "type python3 {} {}\\n\nwait-text fake-agent ready\n",
            agent.display(),
            config.display()
        ),
    )
    .unwrap();
    let o = yahui(&control, &["term", "script", "live", "--tab", &tab, "--cols", "100", "--rows", "30", script.to_str().unwrap()]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));

    // The catalog names the agent, then binds its process to its session.
    let cat = json_lines(&yahui(&reader, &["catalog", "live"])).pop().unwrap();
    let pane = cat["panes"].as_array().unwrap().iter().find(|p| p["tab_id"] == tab.as_str()).unwrap().clone();
    let terminal = pane["content"]["terminal_id"].as_str().unwrap().to_owned();
    let bound = json_lines(&yahui(
        &reader,
        &["catalog", "live", "--wait", "terminals.transcript_state=locating"],
    ))
    .pop()
    .unwrap();
    let t = bound["terminals"].as_array().unwrap().iter().find(|t| t["id"] == terminal.as_str()).unwrap().clone();
    assert_eq!(t["agent"]["kind"], "claude", "{t}");
    assert_eq!(t["chat_binding"]["state"], "bound", "{t}");
    assert_eq!(t["chat_binding"]["follow"], "launch_session");
    let conversation = t["chat_binding"]["conversation_id"].as_str().unwrap().to_owned();
    assert_eq!(t["active_conversation_id"], conversation.as_str());

    // Before the first prompt: an empty conversation, already bound.
    let snap = json_lines(&yahui(&reader, &["agent", "live", &terminal, "--json"])).remove(0);
    assert_eq!(snap["type"], "snapshot");
    assert_eq!(snap["conversation"]["id"], conversation.as_str());
    assert_eq!(snap["conversation"]["terminal_id"], terminal.as_str());
    assert_eq!(snap["items"], serde_json::json!([]));
    assert!(snap["live"]["activity"]["state"].is_string(), "{snap}");

    // Follow while the agent works (read-only device, through the hub).
    let mut follow = Command::new(YAHUI)
        .arg("--hubs")
        .arg(&reader)
        .args(["--timeout", "40", "agent", "live", &terminal, "--json", "--follow"])
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap();
    let (tx, rx) = std::sync::mpsc::channel::<Value>();
    let out = follow.stdout.take().unwrap();
    std::thread::spawn(move || {
        for l in BufReader::new(out).lines().map_while(Result::ok) {
            if let Ok(v) = serde_json::from_str(&l) {
                if tx.send(v).is_err() {
                    return;
                }
            }
        }
    });
    let first = rx.recv_timeout(Duration::from_secs(30)).expect("follow snapshot");
    assert_eq!(first["type"], "snapshot");

    for n in 1..=2 {
        std::fs::write(&script, format!("type prompt number {n}\\n\nwait-text fake: answered {n}\n")).unwrap();
        let o = yahui(&control, &["term", "script", "live", "--tab", &tab, "--cols", "100", "--rows", "30", script.to_str().unwrap()]);
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        // The follower sees the new turn's items arrive (one or more patches).
        let mut got: Vec<String> = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(20);
        while !(got.contains(&"user_message".to_owned()) && got.iter().filter(|k| *k == "assistant_message").count() >= 1 && got.contains(&"tool_call".to_owned())) {
            let left = deadline.saturating_duration_since(Instant::now());
            let v = rx.recv_timeout(left).unwrap_or_else(|_| panic!("turn {n}: items not followed; got {got:?}"));
            if v["type"] == "items" {
                got.extend(kinds(&v["items"]));
                for it in v["items"].as_array().unwrap() {
                    if it["kind"] == "tool_call" && it["state"] == "succeeded" {
                        assert_eq!(it["display"]["type"], "shell");
                        assert_eq!(it["display"]["command"], format!("echo {n}"));
                    }
                }
            }
        }
    }
    let _ = follow.kill();
    let _ = follow.wait();

    // A plain dump after the fact: two turns, ended, in order.
    let dump = json_lines(&yahui(&reader, &["agent", "live", &conversation, "--json"])).remove(0);
    assert_eq!(
        kinds(&dump["items"]),
        ["user_message", "tool_call", "assistant_message", "user_message", "tool_call", "assistant_message"]
    );
    let turns = dump["turns"].as_array().unwrap();
    assert_eq!(turns.len(), 2);
    assert!(turns.iter().all(|t| t["state"] == "ended" && t["outcome"] == "completed"), "{turns:?}");
    // Text form for people.
    let text = yahui(&reader, &["agent", "live", &terminal]);
    let text = String::from_utf8_lossy(&text.stdout);
    assert!(text.contains("user: prompt number 2"), "{text}");
    assert!(text.contains("$ echo 2"), "{text}");

    // The agent exits: the terminal has no agent any more, the binding goes.
    std::fs::write(&script, "type exit\\n\nwait-text $\n").unwrap();
    let _ = yahui(&control, &["term", "script", "live", "--tab", &tab, "--cols", "100", "--rows", "30", script.to_str().unwrap()]);
    let after = json_lines(&yahui(&reader, &["catalog", "live", "--wait", "terminals.agent=null"])).pop().unwrap();
    let t = after["terminals"].as_array().unwrap().iter().find(|t| t["id"] == terminal.as_str()).unwrap().clone();
    assert_eq!(t["chat_binding"]["state"], "unavailable", "{t}");
}

/// A TUI-like fake agent for sending: raw terminal input, bracketed paste on,
/// Enter submits the input box, Esc stops a running turn (Claude Code
/// 2.1.332's interrupt key, observed). It writes the
/// same per-process record and transcript records as [`FAKE_AGENT`], and a
/// log of what it received (`argv[2]`, JSON lines) so the test can compare
/// the exact text. A prompt starting with `work` starts a long turn: the
/// window title shows Claude's working spinner (Herdr's claude manifest
/// `osc_title_working`) until it ends or Esc stops it (the documented
/// interrupt marker is recorded).
const FAKE_TUI: &str = r#"
import json, os, sys, time, uuid, tty, select
config, logp = sys.argv[1], sys.argv[2]
pid = os.getpid()
if os.path.exists('/proc/self/stat'):
    stat = open('/proc/self/stat').read()
    start = stat[stat.rindex(')') + 2:].split()[19]
    domain = 'linux:%s:%s' % (open('/etc/machine-id').read().strip(), os.readlink('/proc/self/ns/pid'))
else:
    # macOS: what the binding reads there (`ps lstart` in UTC; domain "darwin").
    import subprocess
    start = ' '.join(subprocess.run(['/bin/ps', '-p', str(pid), '-o', 'lstart='], capture_output=True, text=True,
                                    env={'LC_ALL': 'C', 'TZ': 'UTC'}).stdout.split())
    domain = 'darwin'
sid = str(uuid.uuid4())
cwd = os.getcwd()
os.makedirs(os.path.join(config, 'sessions'), exist_ok=True)
rec = {'pid': pid, 'sessionId': sid, 'cwd': cwd, 'startedAt': int(time.time() * 1000), 'procStart': start,
       'version': '0.0.0-fake', 'kind': 'interactive', 'entrypoint': 'cli', 'pidDomain': domain,
       'status': 'idle'}
with open(os.path.join(config, 'sessions', '%d.json' % pid), 'w') as f:
    json.dump(rec, f)
proj = os.path.join(config, 'projects', ''.join(c if c.isalnum() else '-' for c in cwd))
os.makedirs(proj, exist_ok=True)
path = os.path.join(proj, sid + '.jsonl')
last = None
def write(r):
    global last
    r.update({'uuid': str(uuid.uuid4()), 'parentUuid': last, 'sessionId': sid, 'cwd': cwd, 'version': '0.0.0-fake',
              'timestamp': time.strftime('%Y-%m-%dT%H:%M:%S.000Z', time.gmtime()), 'isSidechain': False, 'userType': 'external'})
    last = r['uuid']
    with open(path, 'a') as f:
        f.write(json.dumps(r) + '\n')
def log(ev):
    ev['session'] = sid
    with open(logp, 'a') as f:
        f.write(json.dumps(ev) + '\n')
def out(s):
    os.write(1, s.encode())
fd = 0
saved = __import__('termios').tcgetattr(fd)
tty.setraw(fd)
# Claude Code's input box as 2.1.332 draws it (two full-width rules around
# the empty `❯` row, the mode line below): the source reads the screen
# before it types (typing gate) and refuses an unrecognised one.
RULE = '\u2500' * 24
def prompt():
    out('\r\n' + RULE + '\r\n\u276f \r\n' + RULE + '\r\n  \u23f8 manual mode on \u00b7 ? for shortcuts\r\n')
out('\x1b[?2004h\x1b]0;claude\x07fake-agent ready\r\n')
prompt()
n = 0
working = None
def answer(text):
    write({'type': 'assistant', 'message': {'id': 'a%d' % n, 'role': 'assistant', 'model': 'fake-model', 'stop_reason': 'end_turn',
           'content': [{'type': 'text', 'text': text}]}})
def submit(text):
    global n, working
    n += 1
    log({'event': 'submit', 'text': text})
    write({'type': 'user', 'origin': {'kind': 'human'}, 'message': {'role': 'user', 'content': text}})
    if text.startswith('work'):
        working = time.time() + 40
        out('\x1b]0;⠋ Working\x07working...\r\n')
    else:
        answer('answer %d' % n)
        out('fake: answered %d\r\n' % n)
        prompt()
def key(name):
    global working
    log({'event': 'key', 'key': name, 'working': working is not None})
    if working is not None and name == 'esc':
        working = None
        write({'type': 'user', 'message': {'role': 'user', 'content': [{'type': 'text', 'text': '[Request interrupted by user]'}]}})
        out('\x1b]0;claude\x07interrupted\r\n')
        prompt()
buf = b''
pending = b''
pasting = False
try:
    while True:
        r, _, _ = select.select([fd], [], [], 0.2)
        if working is not None and time.time() > working:
            working = None
            answer('done working')
            out('\x1b]0;claude\x07done\r\n')
            prompt()
        if not r:
            # A lone Esc (no sequence followed within the timeout) is the key.
            if pending == b'\x1b' and not pasting:
                pending = b''
                key('esc')
            continue
        data = os.read(fd, 65536)
        if not data:
            break
        pending += data
        while pending:
            if pasting:
                i = pending.find(b'\x1b[201~')
                if i < 0:
                    keep = 5
                    buf += pending[:-keep] if len(pending) > keep else b''
                    pending = pending[-keep:] if len(pending) > keep else pending
                    break
                buf += pending[:i]
                pending = pending[i + 6:]
                pasting = False
                continue
            if pending.startswith(b'\x1b[200~'):
                pasting = True
                pending = pending[6:]
                continue
            if pending[:1] == b'\x1b' and len(pending) < 6 and b'\x1b[200~'.startswith(pending):
                break
            c, pending = pending[:1], pending[1:]
            if c == b'\r':
                text = buf.decode('utf-8')
                buf = b''
                if text.strip() == 'exit':
                    raise SystemExit
                submit(text)
            elif c == b'\x03':
                key('ctrl+c')
            elif c == b'\x1b':
                key('esc')
            else:
                buf += c
finally:
    __import__('termios').tcsetattr(fd, __import__('termios').TCSADRAIN, saved)
    out('\x1b[?2004l')
"#;

fn json_out(o: &Output) -> Vec<Value> {
    String::from_utf8_lossy(&o.stdout).lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
}

fn agent_log(p: &Path) -> Vec<Value> {
    std::fs::read_to_string(p).unwrap_or_default().lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
}

fn wait_until<T>(what: &str, secs: u64, mut f: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(secs);
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(Instant::now() < deadline, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
#[ignore = "set HERDR_BIN to a herdr v0.9.5 binary to run"]
fn prompts_and_stops_typed_into_a_terminal_agent_with_receipts() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let herdr = Herdr::start();
    let w = World::new();
    let config = w.root().join("claude-config");
    std::fs::create_dir_all(&config).unwrap();
    let agent_dir = w.root().join("bin");
    std::fs::create_dir_all(&agent_dir).unwrap();
    let agent = agent_dir.join("claude");
    std::fs::write(&agent, FAKE_TUI).unwrap();
    let received = w.root().join("received.jsonl");
    let delay = w.root().join("delay-ms");
    let (bridge, state) = herdr_bridge_env(w.root(), &herdr, &config, &[("YAHUI_TEST_AGENT_INPUT_DELAY_MS", delay.to_str().unwrap())]);
    let placeholder = w.source("unused");
    let mut hub = w.hub("HA", &placeholder, &[]);
    hub.local_bridge = bridge;
    hub.local_label = "live".into();
    let hub = hub.start();
    let control = w.root().join("control.json");
    let control_invite = hub.device("cli", "control");
    std::fs::write(&control, serde_json::to_string(&vec![control_invite.clone()]).unwrap()).unwrap();
    let reader = w.root().join("reader.json");
    std::fs::write(&reader, serde_json::to_string(&vec![hub.device("phone", "read")]).unwrap()).unwrap();
    struct Daemon(PathBuf);
    impl Daemon {
        fn pid(&self) -> Option<i32> {
            std::fs::read_to_string(self.0.join("lock")).ok().and_then(|s| s.trim().parse::<i32>().ok())
        }
    }
    impl Drop for Daemon {
        fn drop(&mut self) {
            if let Some(pid) = self.pid() {
                if alive(pid) {
                    // SAFETY: a process this test started.
                    unsafe { libc::kill(pid, libc::SIGKILL) };
                }
            }
        }
    }
    let daemon = Daemon(state);

    // A workspace whose shell starts the (simulated) agent.
    let work = herdr.home().join("work");
    let input = serde_json::json!({"folder": work, "label": "agent-ws"}).to_string();
    let rec = json_lines(&yahui(&control, &["cmd", "live", "workspace.create", "--input", &input])).pop().unwrap();
    let tab = rec["result"]["tab_id"].as_str().unwrap().to_owned();
    let script = w.root().join("start.txt");
    let start_agent = |script: &Path| {
        std::fs::write(
            script,
            format!("type python3 {} {} {}\\n\nwait-text fake-agent ready\n", agent.display(), config.display(), received.display()),
        )
        .unwrap();
        let o = yahui(&control, &["term", "script", "live", "--tab", &tab, "--cols", "100", "--rows", "30", script.to_str().unwrap()]);
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    };
    start_agent(&script);
    let cat = json_lines(&yahui(&reader, &["catalog", "live"])).pop().unwrap();
    let pane = cat["panes"].as_array().unwrap().iter().find(|p| p["tab_id"] == tab.as_str()).unwrap().clone();
    let terminal = pane["content"]["terminal_id"].as_str().unwrap().to_owned();
    let bound = json_lines(&yahui(&control, &["catalog", "live", "--wait", "terminals.transcript_state=locating"])).pop().unwrap();
    let t = bound["terminals"].as_array().unwrap().iter().find(|t| t["id"] == terminal.as_str()).unwrap().clone();
    assert_eq!(t["chat_binding"]["state"], "bound", "{t}");
    let conversation = t["chat_binding"]["conversation_id"].as_str().unwrap().to_owned();
    let token = t["chat_binding"]["token"].as_str().unwrap().to_owned();
    let runtime_id = t["runtime_id"].as_str().unwrap().to_owned();
    let machine = bound["machine_id"].as_str().unwrap().to_owned();

    // Capabilities through the hub: a control device may prompt now (Herdr
    // reports the idle agent), a read device sees view_only.
    let caps = |hubs: &Path| {
        let snap = json_lines(&yahui(hubs, &["agent", "live", &terminal, "--json"])).remove(0);
        snap["capabilities"].clone()
    };
    let c = wait_until("prompt offered", 30, || {
        let c = caps(&control);
        (c["available"].as_array().is_some_and(|a| a.iter().any(|k| k == "prompt.submit"))).then_some(c)
    });
    assert_eq!(c["unavailable"]["agent.interrupt"], "not_working", "{c}");
    // Claude Code takes attachments (its input definition): the policy is offered.
    assert!(c.get("attachments").is_some(), "{c}");
    let c = caps(&reader);
    assert_eq!(c["unavailable"]["prompt.submit"], "view_only", "{c}");
    assert_eq!(c["unavailable"]["agent.interrupt"], "view_only", "{c}");

    // A read device is refused by the hub; nothing reaches the agent.
    let o = yahui(&reader, &["agent", "send", "live", &terminal, "from the phone"]);
    assert!(!o.status.success());
    assert!(String::from_utf8_lossy(&o.stderr).contains("read permission only"), "{}", String::from_utf8_lossy(&o.stderr));

    // A prompt through the control device: the agent receives exactly the
    // text (multi-line, non-ASCII, a tab); the record shows the user
    // message; the outbox empties.
    let text = "first line\nsecond line · 中文 ✓ ü\n\tindented — end";
    let mut send = Command::new(YAHUI)
        .arg("--hubs")
        .arg(&control)
        .args(["--timeout", "30", "agent", "send", "live", &terminal, "--stdin", "--wait"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    std::io::Write::write_all(&mut send.stdin.take().unwrap(), text.as_bytes()).unwrap();
    let o = send.wait_with_output().unwrap();
    let lines = json_out(&o);
    assert!(o.status.success(), "{lines:?} {}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(lines[0]["type"], "receipt");
    assert_eq!(lines[0]["receipt"], "delivered", "{lines:?}");
    let shown = lines.iter().find(|l| l["type"] == "shown").unwrap_or_else(|| panic!("{lines:?}"));
    assert!(shown["item_id"].as_str().is_some_and(|i| i.starts_with("u:")), "{shown}");
    let log = agent_log(&received);
    assert_eq!(log.len(), 1, "{log:?}");
    assert_eq!(log[0]["event"], "submit");
    assert_eq!(log[0]["text"], text);
    let dump = json_lines(&yahui(&reader, &["agent", "live", &conversation, "--json"])).remove(0);
    let user = dump["items"].as_array().unwrap().iter().find(|i| i["kind"] == "user_message").unwrap().clone();
    assert_eq!(user["blocks"][0]["body"]["text"], text);

    // Refused texts: nothing typed.
    for (bad, why) in [("a\u{1b}[201~b", "control_characters"), ("  ", "empty_text")] {
        let o = yahui(&control, &["agent", "send", "live", &terminal, bad]);
        assert_eq!(o.status.code(), Some(3));
        let l = json_out(&o).remove(0);
        assert_eq!((l["receipt"].as_str(), l["reason"].as_str()), (Some("refused"), Some(why)), "{l}");
    }
    let o = yahui(&control, &["agent", "stop", "live", &terminal]);
    assert_eq!(json_out(&o)[0]["reason"], "not_working");
    assert_eq!(agent_log(&received).len(), 1);

    // Stop: a long turn (Herdr reads the working spinner), then the
    // documented key once; "stopped" comes from the agent's state.
    let o = yahui(&control, &["agent", "send", "live", &terminal, "work for a while"]);
    assert_eq!(json_out(&o)[0]["receipt"], "delivered", "{}", String::from_utf8_lossy(&o.stdout));
    wait_until("stop offered", 30, || {
        caps(&control)["available"].as_array().is_some_and(|a| a.iter().any(|k| k == "agent.interrupt")).then_some(())
    });
    let o = yahui(&control, &["agent", "stop", "live", &terminal, "--wait"]);
    let lines = json_out(&o);
    assert!(o.status.success(), "{lines:?}");
    assert_eq!(lines[0]["receipt"], "delivered");
    assert_eq!(lines.last().unwrap()["type"], "stopped", "{lines:?}");
    let log = agent_log(&received);
    let k = log.iter().find(|e| e["event"] == "key").unwrap_or_else(|| panic!("{log:?}"));
    assert_eq!((k["key"].as_str(), k["working"].as_bool()), (Some("esc"), Some(true)));
    assert_eq!(log.iter().filter(|e| e["event"] == "key").count(), 1, "pressed once");
    let dump = json_lines(&yahui(&reader, &["agent", "live", &conversation, "--json"])).remove(0);
    let last_turn = dump["turns"].as_array().unwrap().last().unwrap().clone();
    let transcripts = || -> String {
        let mut out = String::new();
        for d in std::fs::read_dir(config.join("projects")).unwrap().flatten() {
            for f in std::fs::read_dir(d.path()).unwrap().flatten() {
                out += &std::fs::read_to_string(f.path()).unwrap_or_default();
            }
        }
        out
    };
    assert_eq!(last_turn["outcome"], "interrupted", "{last_turn}
{}", transcripts());

    // A delivery whose result is cut: the source is killed between the
    // durable `dispatching` and typing. It ends outcome_unknown, holds the
    // terminal, and stays unknown until resolved; nothing is resent.
    std::fs::write(&delay, "15000").unwrap();
    let o = yahui_t(&control, 4, &["agent", "send", "live", &terminal, "cut short"]);
    let l = json_out(&o).remove(0);
    assert_eq!(l["receipt"], "pending", "{l}");
    let cut = l["command_id"].as_str().unwrap().to_owned();
    std::fs::remove_file(&delay).unwrap();
    let pid = daemon.pid().unwrap();
    // SAFETY: the source daemon this test started.
    unsafe { libc::kill(pid, libc::SIGKILL) };
    wait_until("daemon gone", 10, || (!alive(pid)).then_some(()));
    // The hub's bridge starts the source again; the journal says unknown.
    let rec = wait_until("unknown after restart", 60, || {
        let o = yahui(&control, &["agent", "check", "live", &cut]);
        json_out(&o).pop().filter(|l| l["receipt"] == "unknown")
    });
    assert_eq!(rec["command"]["state"], "outcome_unknown", "{rec}");
    let held = wait_until("held terminal", 30, || {
        let c = json_lines(&yahui(&control, &["catalog", "live"])).pop()?;
        c["terminals"].as_array()?.iter().find(|t| t["id"] == terminal.as_str() && t["write_gate"] == "cleaning").cloned()
    });
    assert_eq!(held["write_gate"], "cleaning");
    let o = yahui(&control, &["agent", "send", "live", &terminal, "while held"]);
    assert_eq!(json_out(&o)[0]["reason"], "outcome_unknown", "{}", String::from_utf8_lossy(&o.stdout));
    assert!(!agent_log(&received).iter().any(|e| e["text"] == "cut short" || e["text"] == "while held"));
    let o = yahui(&control, &["agent", "resolve", "live", &cut]);
    let r = json_out(&o).remove(0);
    assert_eq!(r["command"]["state"], "outcome_unknown");
    assert!(r["command"]["resolved_at"].is_string(), "{r}");
    let o = yahui(&control, &["agent", "check", "live", &cut]);
    assert_eq!(json_out(&o)[0]["resolved"], true);
    // After the restart Herdr may report the agent's status again only
    // later: wait for the offer, as a client would.
    wait_until("prompt offered after resolving", 30, || {
        caps(&control)["available"].as_array().is_some_and(|a| a.iter().any(|k| k == "prompt.submit")).then_some(())
    });
    let o = yahui(&control, &["agent", "send", "live", &terminal, "after resolving", "--wait"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stdout));
    assert!(!agent_log(&received).iter().any(|e| e["text"] == "cut short"), "never resent");

    // A stale binding: the agent restarts (a new process, a new session).
    // An intent naming the old binding is refused; nothing is typed.
    std::fs::write(&script, "type exit\\n\nwait-text $\n").unwrap();
    let o = yahui(&control, &["term", "script", "live", "--tab", &tab, "--cols", "100", "--rows", "30", script.to_str().unwrap()]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    start_agent(&script);
    let rt = tokio::runtime::Runtime::new().unwrap();
    let out = rt.block_on(async {
        let cl = yahui_client::Client::start(vec![control_invite.clone()], yahui_client::ClientOptions::default());
        let m = yahui_protocol::MachineId::from(machine.as_str());
        cl.wait_for(Duration::from_secs(30), |c| c.route_conn(&m)).await.expect("route");
        let intent = yahui_protocol::agent::AgentIntent::Prompt(yahui_protocol::agent::PromptSubmit {
            text: "to the old process".into(),
            attachments: vec![],
            delivery: None,
            force: false,
        });
        let target = yahui_protocol::agent::AgentTarget {
            conversation_id: conversation.as_str().into(),
            binding_token: token.as_str().into(),
            runtime_epoch: None,
        };
        let p = intent.to_submit(m, yahui_client::new_command_id(), terminal.as_str().into(), &target);
        let out = cl.submit_params(p, Duration::from_secs(30)).await.expect("recorded");
        cl.shutdown();
        out.command
    });
    let _ = runtime_id;
    assert_eq!(out.state, yahui_protocol::command::CommandState::Failed);
    assert_eq!(out.error.as_ref().unwrap().code.as_str(), "binding_changed", "{out:?}");
    let log = agent_log(&received);
    assert!(!log.iter().any(|e| e["text"] == "to the old process"), "{log:?}");
    // The new binding takes prompts.
    wait_until("rebound", 30, || {
        let c = json_lines(&yahui(&control, &["catalog", "live"])).pop()?;
        let t = c["terminals"].as_array()?.iter().find(|t| t["id"] == terminal.as_str())?.clone();
        (t["chat_binding"]["state"] == "bound" && t["chat_binding"]["token"] != token.as_str()).then_some(())
    });
    wait_until("prompt offered to the new process", 30, || {
        caps(&control)["available"].as_array().is_some_and(|a| a.iter().any(|k| k == "prompt.submit")).then_some(())
    });
    let o = yahui(&control, &["agent", "send", "live", &terminal, "to the new process", "--wait"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stdout));
    let log = agent_log(&received);
    let sessions: std::collections::BTreeSet<&str> = log.iter().filter_map(|e| e["session"].as_str()).collect();
    assert_eq!(sessions.len(), 2, "{log:?}");
    assert_eq!(log.last().unwrap()["text"], "to the new process");
}
