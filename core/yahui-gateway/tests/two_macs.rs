//! Two Macs that manage the same machines (docs/02-gateway/02.07 "Two
//! Macs"): two real app hubs on this computer, each with its own home,
//! version and payload, machines reached over a fake ssh (the remote's HOME
//! is chosen by the target), the fake backend and the real client library.
//!
//! - Versions: a machine's gateway only moves up; two Macs of different
//!   versions share it without replacing it back and forth; a newer one
//!   that no longer takes this Mac's commands is left alone and said so.
//! - Per-manager settings: listening while any Mac wants it, each Mac's
//!   relay under its own id, each Mac's devices told their own relay;
//!   removing the machine on one Mac leaves the other's use of it intact.
//! - A Mac that is both an app host and the other Mac's machine: one
//!   source, two hubs on distinct ports, nothing stops the other's
//!   processes; Macs that list each other do not recurse.
//! - A device paired with both Macs: each machine once, one slot per
//!   machine hub with the better permission, kept while either Mac offers it.

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use yahui_client::route::RouteKind;
use yahui_client::{Client, ClientOptions, ConnectOptions, Invite};
use yahui_protocol::jsonrpc::Permission;
use yahui_relay::server::TestRelay;

const TIMEOUT: Duration = Duration::from_secs(40);

fn gateway() -> PathBuf {
    let exe = std::env::current_exe().unwrap();
    exe.ancestors()
        .skip(1)
        .map(|d| d.join("yahui-gateway"))
        .find(|p| p.is_file())
        .expect("yahui-gateway is built by `cargo test`")
}

fn wait<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// The fake ssh: the target names the machine (`me@box`, `me@maca`,
/// `me@macb`): its HOME and its fake world under `$FAKE_ROOT`.
const FAKE_SSH: &str = r#"#!/bin/sh
while [ $# -gt 0 ]; do
  case "$1" in
    -o) shift 2 ;;
    --) shift; break ;;
    -*) shift ;;
    *) break ;;
  esac
done
target="$1"; shift
cmd="$*"
name="${target#*@}"
echo "$target $cmd" >> "$FAKE_ROOT/ssh.log"
cmd=$(printf '%s' "$cmd" | sed "s|--backend herdr|--backend fake --fake-world $FAKE_ROOT/$name-world.json|")
HOME="$FAKE_ROOT/$name-home" exec /bin/sh -c "$cmd"
"#;

struct World {
    dir: tempfile::TempDir,
    _herdr: Vec<std::os::unix::net::UnixListener>,
}

impl World {
    fn new() -> World {
        // Under /tmp, not the temporary folder: macOS's per-user one ($TMPDIR, about 50 bytes)
        // leaves no room for the hub's socket path (103 bytes) under a machine's home.
        let dir = tempfile::Builder::new().prefix("y2m").tempdir_in("/tmp").unwrap();
        let root = dir.path().to_owned();
        let bin = root.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("ssh"), FAKE_SSH).unwrap();
        std::fs::set_permissions(bin.join("ssh"), std::fs::Permissions::from_mode(0o755)).unwrap();
        // Herdr "runs" on every machine (its socket answers; the fake backend serves).
        let mut herdr = Vec::new();
        for m in ["box", "maca", "macb"] {
            let d = root.join(format!("{m}-home/.config/herdr"));
            std::fs::create_dir_all(&d).unwrap();
            herdr.push(std::os::unix::net::UnixListener::bind(d.join("herdr.sock")).unwrap());
        }
        World { dir, _herdr: herdr }
    }
    fn root(&self) -> &Path {
        self.dir.path()
    }
    /// A machine's `~/.yahui`.
    fn yahui_dir(&self, m: &str) -> PathBuf {
        self.root().join(format!("{m}-home/.yahui"))
    }
    fn world(&self, m: &str) -> PathBuf {
        self.root().join(format!("{m}-world.json"))
    }
}

impl Drop for World {
    fn drop(&mut self) {
        for m in ["box", "maca", "macb"] {
            let d = self.yahui_dir(m);
            let _ = Command::new(gateway())
                .args(["machine-hub", "stop", "--home"])
                .arg(&d)
                .output();
            let _ = Command::new(gateway())
                .args(["stop", "--state-dir"])
                .arg(d.join("state"))
                .output();
        }
        if std::thread::panicking() {
            for l in [
                "a/app/logs/hub.log",
                "b/app/logs/hub.log",
                "maca-home/.local/share/yahui/logs/hub.log",
                "macb-home/.local/share/yahui/logs/hub.log",
                "box-home/.yahui/hub.log",
                "macb-home/.yahui/hub.log",
                "maca-home/.yahui/hub.log",
                "ssh.log",
            ] {
                let p = self.root().join(l);
                if let Ok(t) = std::fs::read_to_string(&p) {
                    let tail: Vec<&str> = t.lines().rev().take(60).collect();
                    eprintln!("===== {l} =====");
                    for line in tail.into_iter().rev() {
                        eprintln!("{line}");
                    }
                }
            }
        }
    }
}

/// One Mac: its HOME, its app home (`None`: the usual place under HOME,
/// so it shares the user's source as the app does), its version and its
/// payloads (wrappers that make the gateway it uploads report that
/// version, as another app's would).
struct Mac {
    name: String,
    root: PathBuf,
    home_env: PathBuf,
    app_home: Option<PathBuf>,
    version: Option<String>,
    manage: Option<String>,
    direct_port: u16,
}

impl Mac {
    fn new(w: &World, name: &str, version: Option<&str>, manage: Option<&str>) -> Mac {
        let root = w.root().to_owned();
        let home_env = root.join(format!("{name}/mac-home"));
        std::fs::create_dir_all(&home_env).unwrap();
        let m = Mac {
            name: name.into(),
            app_home: Some(root.join(format!("{name}/app"))),
            home_env,
            root,
            version: version.map(str::to_owned),
            manage: manage.map(str::to_owned),
            direct_port: 0,
        };
        m.payloads();
        m
    }

    /// A Mac whose HOME is machine `machine`'s and whose app home is in
    /// the usual place (it is also a machine of the other Mac).
    fn host(w: &World, name: &str, machine: &str) -> Mac {
        let mut m = Mac::new(w, name, None, None);
        m.home_env = w.root().join(format!("{machine}-home"));
        m.app_home = None;
        m
    }

    fn payloads(&self) {
        let dir = self.root.join(format!("{}/payloads", self.name));
        std::fs::create_dir_all(&dir).unwrap();
        let mut vars = String::new();
        if let Some(v) = &self.version {
            vars.push_str(&format!(" YAHUI_GATEWAY_TEST_VERSION='{v}'"));
        }
        if let Some(m) = &self.manage {
            vars.push_str(&format!(" YAHUI_GATEWAY_TEST_MANAGE='{m}'"));
        }
        let script = format!(
            "#!/bin/sh\nexec env -u YAHUI_GATEWAY_TEST_VERSION -u YAHUI_GATEWAY_TEST_MANAGE{vars} '{}' \"$@\"\n",
            gateway().display()
        );
        // macOS: a Mac's own platform too (debug builds take it from YAHUI_PAYLOAD_DIR).
        let this = format!("darwin-{}", std::env::consts::ARCH);
        for plat in ["linux-x86_64", "linux-aarch64", this.as_str()] {
            let p = dir.join(format!("yahui-gateway-{plat}"));
            std::fs::write(&p, &script).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    fn app_home(&self) -> PathBuf {
        self.app_home.clone().unwrap_or_else(|| {
            if cfg!(target_os = "macos") {
                self.home_env.join("Library/Application Support/Yahui")
            } else {
                self.home_env.join(".local/share/yahui")
            }
        })
    }

    fn env(&self, c: &mut Command) {
        c.env_clear()
            .env("HOME", &self.home_env)
            .env("PATH", std::env::var("PATH").unwrap_or_default())
            .env("YAHUI_SSH", self.root.join("bin/ssh"))
            .env(
                "YAHUI_PAYLOAD_DIR",
                self.root.join(format!("{}/payloads", self.name)),
            )
            .env("FAKE_ROOT", &self.root)
            .env("YAHUI_NO_TAILSCALE", "1")
            .env("YAHUI_GATEWAY_TEST_LOOPBACK", "1")
            .env(
                "YAHUI_GATEWAY_TEST_DIRECT_PORT",
                self.direct_port.to_string(),
            )
            .env("YAHUI_GATEWAY_TEST_SYNC_MS", "300")
            .env("YAHUI_LOG", "debug");
        if let Some(v) = &self.version {
            c.env("YAHUI_GATEWAY_TEST_VERSION", v);
        }
        if let Some(m) = &self.manage {
            c.env("YAHUI_GATEWAY_TEST_MANAGE", m);
        }
    }

    fn run(&self, args: &[&str]) -> (bool, Vec<Value>) {
        let mut c = Command::new(gateway());
        self.env(&mut c);
        c.args(args).stdin(Stdio::null());
        if let Some(h) = &self.app_home {
            c.arg("--home").arg(h);
        }
        let out = c.output().unwrap();
        let lines = String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect();
        (out.status.success(), lines)
    }

    fn last(&self, args: &[&str]) -> Value {
        self.run(args).1.pop().unwrap_or(Value::Null)
    }

    fn start(&self) -> String {
        let r = self.last(&["hub-ctl", "start"]);
        assert_eq!(r["event"], "ready", "{}: {r}", self.name);
        r["gateway_id"].as_str().unwrap().to_owned()
    }

    fn listen(&self, on: bool, port: u16) {
        let port = port.to_string();
        let s = self.last(&[
            "hub-ctl",
            "listen",
            if on { "--on" } else { "--off" },
            "--port",
            &port,
        ]);
        assert_eq!(s["listening"]["enabled"], on, "{s}");
    }

    fn add(&self, target: &str) -> String {
        let done = self.last(&["machines", "add", "--target", target]);
        assert_eq!(done["event"], "done", "{}: {done}", self.name);
        done["machine"]["id"].as_str().unwrap().to_owned()
    }

    fn links(&self) -> Vec<Value> {
        self.last(&["machines", "list"])["machines"]
            .as_array()
            .cloned()
            .unwrap_or_default()
    }

    /// The machine's link once online.
    fn online(&self, id: &str) -> Value {
        wait(&format!("{} sees {id} online", self.name), || {
            self.links()
                .into_iter()
                .find(|m| m["machine"]["id"] == id && m["link"]["connection"] == "online")
        })
    }

    fn machine(&self, id: &str) -> Value {
        let f: Value =
            serde_json::from_slice(&std::fs::read(self.app_home().join("machines.json")).unwrap())
                .unwrap();
        f["machines"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["id"] == id)
            .cloned()
            .unwrap_or(Value::Null)
    }

    /// This Mac's replication state of a machine (`devices list`).
    fn replica(&self, id: &str) -> Value {
        self.last(&["devices", "list"])["machines"][id].clone()
    }

    fn pair(&self, rt: &tokio::runtime::Runtime, permission: &str) -> Invite {
        let mut c = Command::new(gateway());
        self.env(&mut c);
        c.args(["pair", "--permission", permission]);
        if let Some(h) = &self.app_home {
            c.arg("--home").arg(h);
        }
        let mut p = c
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut out = BufReader::new(p.stdout.take().unwrap());
        let mut line = String::new();
        out.read_line(&mut line).unwrap();
        let v: Value = serde_json::from_str(&line).unwrap();
        let text = v["payload"]
            .as_str()
            .unwrap_or_else(|| panic!("{v}"))
            .to_owned();
        let inv = rt
            .block_on(yahui_client::pair(&text, "Phone", "iPhone", &opts()))
            .unwrap();
        let _ = p.wait();
        inv
    }
}

impl Drop for Mac {
    fn drop(&mut self) {
        let _ = self.run(&["hub-ctl", "stop"]);
    }
}

/// `hub.status` (or another owner method) on a hub's local socket.
fn owner_call(socket: &Path, method: &str) -> Option<Value> {
    let mut s = std::os::unix::net::UnixStream::connect(socket).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(3))).ok();
    let mut send = |v: Value| {
        let b = serde_json::to_vec(&v).unwrap();
        let mut f = (b.len() as u32).to_be_bytes().to_vec();
        f.extend(b);
        s.write_all(&f)
    };
    send(
        json!({"jsonrpc": "2.0", "id": "h", "method": "session.hello",
                "params": {"protocols": {}, "device_id": "local-owner",
                           "client": {"platform": "test", "version": "0"}}}),
    )
    .ok()?;
    send(json!({"jsonrpc": "2.0", "id": "m", "method": method, "params": {}})).ok()?;
    loop {
        let mut h = [0u8; 4];
        s.read_exact(&mut h).ok()?;
        let mut b = vec![0u8; u32::from_be_bytes(h) as usize];
        s.read_exact(&mut b).ok()?;
        let v: Value = serde_json::from_slice(&b).ok()?;
        if v["id"] == "m" {
            return v.get("result").cloned();
        }
    }
}

/// A machine hub's `hub.status`.
fn machine_hub(w: &World, m: &str) -> Option<Value> {
    owner_call(&w.yahui_dir(m).join("run/hub.sock"), "hub.status")
}

/// The pid holding a source's state lock.
fn source_pid(dir: &Path) -> Option<i32> {
    std::fs::read_to_string(dir.join("state/lock"))
        .ok()?
        .trim()
        .parse()
        .ok()
}

fn alive(pid: i32) -> bool {
    // SAFETY: signal 0 only checks for existence.
    let exists = unsafe { libc::kill(pid, 0) == 0 };
    exists
        && Command::new("ps")
            .args(["-o", "stat=", "-p", &pid.to_string()])
            .output()
            .map(|o| {
                o.status.success() && !String::from_utf8_lossy(&o.stdout).trim().starts_with('Z')
            })
            .unwrap_or(false)
}

/// What the machine's installed gateway says it is.
fn installed(w: &World, m: &str) -> Value {
    let out = Command::new(w.yahui_dir(m).join("yahui-gateway"))
        .arg("build-info")
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .output()
        .unwrap();
    serde_json::from_slice(&out.stdout).unwrap_or(Value::Null)
}

fn opts() -> ConnectOptions {
    ConnectOptions {
        timeout: Duration::from_secs(3),
        stagger: Duration::from_millis(100),
        ..ConnectOptions::default()
    }
}

fn client(invites: Vec<Invite>) -> Client {
    Client::start(
        invites,
        ClientOptions {
            connect: opts(),
            reconnect_base: Duration::from_millis(50),
            reconnect_max: Duration::from_millis(300),
            discovery_limit: Duration::from_secs(2),
            ..ClientOptions::default()
        },
    )
}

/// A free port `p` whose next one is free too, for a Mac whose app hub
/// takes `p` and whose machine hub takes `p + 1`. Below every system's
/// ephemeral range (macOS 49152–65535, Linux 32768–60999): macOS hands
/// those out in order, so after `p` from `bind(…:0)` the next port 0
/// anywhere on the computer is `p + 1`. Another test's hub listening on
/// port 0 got it, on every interface, and this machine hub could listen
/// nowhere.
fn free_port_pair() -> u16 {
    let free = |p: u16| {
        ["127.0.0.1", "0.0.0.0"]
            .iter()
            .all(|ip| std::net::TcpListener::bind((*ip, p)).is_ok())
    };
    // Test processes running at once start at different places.
    let start = std::process::id() % 6000;
    (0..6000)
        .map(|i| 20000 + 2 * ((start + i) % 6000) as u16)
        .find(|&p| free(p) && free(p + 1))
        .expect("a free pair of ports below 32000")
}

#[test]
fn two_macs_of_different_versions_share_a_machine_without_replacing_it_back_and_forth() {
    let w = World::new();
    let a = Mac::new(&w, "a", Some("0.0.3 (aaaaaaaaaaaa)"), None);
    let b = Mac::new(&w, "b", Some("0.0.4 (bbbbbbbbbbbb)"), None);
    a.start();
    b.start();
    a.listen(true, 0);
    b.listen(true, 0);

    // The older Mac installs first, then the newer one updates the machine once.
    let ida = a.add("me@box");
    assert_eq!(installed(&w, "box")["version"], "0.0.3 (aaaaaaaaaaaa)");
    let idb = b.add("me@box");
    assert_eq!(installed(&w, "box")["version"], "0.0.4 (bbbbbbbbbbbb)");
    let ma = a.online(&ida);
    let mb = b.online(&idb);
    assert_eq!(
        ma["link"]["machine_id"], mb["link"]["machine_id"],
        "one machine, one identity"
    );
    // Both synced; the older Mac reports the newer gateway, no error.
    let rep = wait("both Macs synced", || {
        let ra = a.replica(&ida);
        let rb = b.replica(&idb);
        (ra["synced_at_unix"].is_u64() && rb["synced_at_unix"].is_u64()).then_some((ra, rb))
    });
    assert!(rep.0["error"].is_null(), "{}", rep.0);
    let src = source_pid(&w.yahui_dir("box")).unwrap();

    // Both bridges connect again (the source restarted under them): each
    // asks the machine's gateway again; neither replaces it.
    let uploads = || {
        std::fs::read_to_string(w.root().join("ssh.log"))
            .unwrap_or_default()
            .matches("cat > ")
            .count()
    };
    let before = uploads();
    let _ = Command::new(gateway())
        .args(["stop", "--state-dir"])
        .arg(w.yahui_dir("box").join("state"))
        .output();
    wait("the source again", || {
        source_pid(&w.yahui_dir("box")).filter(|p| *p != src && alive(*p))
    });
    a.online(&ida);
    b.online(&idb);
    std::thread::sleep(Duration::from_secs(2));
    let src = source_pid(&w.yahui_dir("box")).unwrap();
    let hub = machine_hub(&w, "box").unwrap()["pid"].as_i64().unwrap();
    let synced_a = a.replica(&ida)["synced_at_unix"].clone();
    // For a while (many sync rounds of 300 ms): nothing is replaced,
    // nothing restarts, the older Mac does not sync again.
    std::thread::sleep(Duration::from_secs(4));
    assert_eq!(uploads(), before, "no Mac uploaded its gateway again");
    assert_eq!(installed(&w, "box")["version"], "0.0.4 (bbbbbbbbbbbb)");
    assert_eq!(
        source_pid(&w.yahui_dir("box")),
        Some(src),
        "the source kept running"
    );
    assert_eq!(
        machine_hub(&w, "box").unwrap()["pid"].as_i64(),
        Some(hub),
        "the machine hub kept running"
    );
    let ra = a.replica(&ida);
    assert_eq!(ra["version"], "0.0.4 (bbbbbbbbbbbb)", "{ra}");
    assert_eq!(
        ra["synced_at_unix"], synced_a,
        "the older Mac does not sync every round"
    );
    assert!(ra["error"].is_null(), "{ra}");
    // The .prev is the older Mac's gateway: replaced once, upwards.
    let prev = Command::new(w.yahui_dir("box").join("yahui-gateway.prev"))
        .arg("build-info")
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&prev.stdout).contains("0.0.3"));
}

#[test]
fn a_newer_gateway_that_no_longer_takes_this_macs_commands_is_left_alone() {
    let w = World::new();
    let a = Mac::new(&w, "a", Some("0.0.3 (aaaaaaaaaaaa)"), None);
    // The newer Yahui changed the management interface (it accepts only
    // managers of interface 2).
    let b = Mac::new(&w, "b", Some("0.1.0 (bbbbbbbbbbbb)"), Some("2-2"));
    b.start();
    a.start();
    let idb = b.add("me@box");
    b.online(&idb);
    let src = source_pid(&w.yahui_dir("box")).unwrap();
    let (ok, lines) = a.run(&["machines", "add", "--target", "me@box"]);
    assert!(!ok);
    let e = lines.last().unwrap();
    assert_eq!(e["code"], "newer_yahui", "{e}");
    assert!(
        e["message"]
            .as_str()
            .unwrap()
            .contains("runs a newer Yahui (0.1.0)"),
        "{e}"
    );
    assert!(
        e["remedy"]
            .as_str()
            .unwrap()
            .contains("Update Yahui on this Mac"),
        "{e}"
    );
    assert_eq!(
        installed(&w, "box")["version"],
        "0.1.0 (bbbbbbbbbbbb)",
        "untouched"
    );
    assert_eq!(
        source_pid(&w.yahui_dir("box")),
        Some(src),
        "nothing restarted"
    );
    b.online(&idb);
}

#[test]
fn per_mac_settings_relays_devices_and_removing_the_machine_on_one_mac() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _ctx = rt.enter();
    let w = World::new();
    let a = Mac::new(&w, "a", None, None);
    let b = Mac::new(&w, "b", None, None);
    let gwa = a.start();
    let gwb = b.start();
    a.listen(true, 0);
    b.listen(false, 0);
    let ida = a.add("me@box");
    let idb = b.add("me@box");
    a.online(&ida);
    b.online(&idb);
    let listening = |on: bool| {
        wait(&format!("the machine listening: {on}"), || {
            let s = machine_hub(&w, "box")?;
            let bound = s["listening"]["bound"]
                .as_array()
                .is_some_and(|b| !b.is_empty());
            (bound == on).then_some(s)
        })
    };
    // A wants devices, B does not: it listens (any Mac). B's sync does not
    // turn it off again.
    wait("both synced", || {
        (a.replica(&ida)["listen"] == true && b.replica(&idb)["listen"] == false).then_some(())
    });
    listening(true);
    std::thread::sleep(Duration::from_secs(1));
    listening(true);
    // Each Mac's directory says what it offers: A the machine, B nothing.
    wait("A offers the machine directly, B does not", || {
        (a.machine(&ida)["direct"]["enabled"] == true
            && b.machine(&idb)["direct"]["enabled"] == false)
            .then_some(())
    });
    // The other way round, then neither.
    b.listen(true, 0);
    a.listen(false, 0);
    wait("B offers it", || {
        (b.machine(&idb)["direct"]["enabled"] == true).then_some(())
    });
    listening(true);
    b.listen(false, 0);
    listening(false);
    a.listen(true, 0);
    b.listen(true, 0);
    listening(true);

    // Relays: each Mac has its own credential; the machine listens on both,
    // each under the id that Mac gave it.
    let relay = rt
        .block_on(TestRelay::start("127.0.0.1:0".parse().unwrap(), vec![]))
        .unwrap();
    let hash = |m: &Mac| {
        let pre = m.last(&["relay", "prepare"]);
        let file = pre["secrets_file"]
            .as_str()
            .unwrap_or_else(|| panic!("{pre}"))
            .to_owned();
        let s: Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
        s["RELAY_TOKEN_SHA256"].as_str().unwrap().to_owned()
    };
    relay.set_hashes(vec![hash(&a), hash(&b)]);
    for m in [&a, &b] {
        let r = m.last(&["relay", "setup", "--url", &relay.url()]);
        assert_eq!(r["event"], "relay", "{r}");
    }
    let relays = wait("the machine on both Macs' relays", || {
        let s = machine_hub(&w, "box")?;
        let r = s["manager_relays"].clone();
        (r[&gwa]["state"] == "connected" && r[&gwb]["state"] == "connected").then_some(r)
    });
    let rid_a = a.machine(&ida)["relay_id"].as_str().unwrap().to_owned();
    let rid_b = b.machine(&idb)["relay_id"].as_str().unwrap().to_owned();
    assert_ne!(rid_a, rid_b);
    assert_eq!(relays[&gwa]["relay_id"], rid_a.as_str());
    assert_eq!(relays[&gwb]["relay_id"], rid_b.as_str());
    wait("each Mac's directory names its own relay id", || {
        (a.machine(&ida)["direct"]["relay_id"] == rid_a.as_str()
            && b.machine(&idb)["direct"]["relay_id"] == rid_b.as_str())
        .then_some(())
    });

    // A device of each Mac: on the machine hub, each hears its own Mac's relay.
    let pa = a.pair(&rt, "control");
    let pb = b.pair(&rt, "control");
    wait("both registries on the machine", || {
        let n = std::fs::read_dir(w.yahui_dir("box").join("hub/replicas"))
            .ok()?
            .flatten()
            .filter(|e| {
                std::fs::read_to_string(e.path())
                    .is_ok_and(|t| t.contains(&pa.device_id) || t.contains(&pb.device_id))
            })
            .count();
        (n == 2).then_some(())
    });
    let direct = a.machine(&ida)["direct"].clone();
    let on_machine = |inv: &Invite| Invite {
        gateway_id: direct["gateway_id"].as_str().unwrap().to_owned(),
        cert_sha256: direct["cert_sha256"].as_str().unwrap().to_owned(),
        addresses: serde_json::from_value(direct["addresses"].clone()).unwrap(),
        manager: inv.gateway_id.clone(),
        relay: None,
        ..inv.clone()
    };
    for (inv, rid) in [(&pa, &rid_a), (&pb, &rid_b)] {
        let (c, _n) = rt
            .block_on(yahui_client::Connection::connect(&on_machine(inv), &opts()))
            .unwrap();
        // RelayInfo's wire form: u (URL), t (credential), i (id).
        assert_eq!(
            c.hello["relay"]["i"],
            rid.as_str(),
            "{}",
            c.hello["relay"]["i"]
        );
        c.close();
    }

    // Mac A removes the machine and deletes "its files": B's use stays —
    // the machine hub, B's registry, relay and listener, the source.
    let src = source_pid(&w.yahui_dir("box")).unwrap();
    let hub = machine_hub(&w, "box").unwrap()["pid"].clone();
    let done = a.last(&["machines", "remove", "--id", &ida, "--delete-remote-files"]);
    assert_eq!(done["remote_files"], "kept_shared", "{done}");
    let s = machine_hub(&w, "box").expect("the machine hub still runs");
    assert_eq!(s["pid"], hub);
    assert_eq!(
        source_pid(&w.yahui_dir("box")),
        Some(src),
        "the source still runs"
    );
    assert!(w.yahui_dir("box").join("yahui-gateway").is_file());
    let replicas: Vec<String> = std::fs::read_dir(w.yahui_dir("box").join("hub/replicas"))
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(replicas, [format!("{gwb}.json")]);
    assert!(s["manager_relays"].get(&gwa).is_none(), "{s}");
    assert_eq!(s["manager_relays"][&gwb]["state"], "connected", "{s}");
    assert!(s["listening"]["bound"]
        .as_array()
        .is_some_and(|b| !b.is_empty()));
    // A's device is refused there now; B's still gets in.
    let e = rt
        .block_on(yahui_client::Connection::connect(&on_machine(&pa), &opts()))
        .err()
        .expect("A's device refused");
    let _ = e;
    rt.block_on(yahui_client::Connection::connect(&on_machine(&pb), &opts()))
        .expect("B's device still accepted");
    b.online(&idb);
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(b.replica(&idb)["error"], Value::Null);
    // B removes it too, with its files: now everything goes.
    let done = b.last(&["machines", "remove", "--id", &idb, "--delete-remote-files"]);
    assert_eq!(done["remote_files"], "deleted", "{done}");
    assert!(!w.yahui_dir("box").exists());
    wait("the source stopped", || (!alive(src)).then_some(()));
}

#[test]
fn a_device_paired_with_both_macs_sees_each_machine_once_with_the_better_permission() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _ctx = rt.enter();
    let w = World::new();
    let a = Mac::new(&w, "a", None, None);
    let b = Mac::new(&w, "b", None, None);
    a.start();
    b.start();
    a.listen(true, 0);
    b.listen(true, 0);
    let ida = a.add("me@box");
    let idb = b.add("me@box");
    let pa = a.pair(&rt, "read");
    let pb = b.pair(&rt, "control");
    let gw_box = wait("both directories", || {
        let da = a.machine(&ida)["direct"].clone();
        let db = b.machine(&idb)["direct"].clone();
        (da["enabled"] == true && db["enabled"] == true).then_some(())?;
        assert_eq!(da["gateway_id"], db["gateway_id"], "one machine hub");
        da["gateway_id"].as_str().map(str::to_owned)
    });
    let c = client(vec![pa.clone(), pb.clone()]);
    let box_slot = |c: &Client| -> Vec<Invite> {
        c.hub_invites()
            .into_iter()
            .filter(|i| i.gateway_id == gw_box)
            .collect()
    };
    // One machine, reached directly; one slot for the machine hub, with
    // the control credential (B's) although A's directory came too.
    let mv = rt
        .block_on(c.wait_for(TIMEOUT, |c| {
            let ms = c.machines();
            let s = box_slot(c);
            (ms.len() == 1
                && ms[0].route == Some(RouteKind::Direct)
                && ms[0].routes.len() == 3
                && s.len() == 1
                && s[0].permission == Permission::Control)
                .then(|| json!(ms[0]))
        }))
        .unwrap_or_else(|| panic!("{:?} {:?}", json!(c.machines()), box_slot(&c)));
    let slots = box_slot(&c);
    assert_eq!(slots.len(), 1, "{slots:?}");
    assert_eq!(slots[0].permission, Permission::Control);
    assert_eq!(slots[0].device_id, pb.device_id);
    let _ = mv;
    // B stops offering it (its direct switch off): the slot moves to A's
    // credential and stays; the machine stays reachable directly.
    let r = b.last(&["machines", "direct", "--id", &idb, "--set", "off"]);
    assert_eq!(r["event"], "done", "{r}");
    rt.block_on(c.wait_for(TIMEOUT, |c| {
        let s = box_slot(c);
        (s.len() == 1 && s[0].device_id == pa.device_id).then_some(())
    }))
    .expect("the slot uses A's credential now");
    assert!(!c
        .hub_invites()
        .iter()
        .any(|i| i.gateway_id == gw_box && i.permission == Permission::Control));
    rt.block_on(c.wait_for(TIMEOUT, |c| {
        let ms = c.machines();
        (ms.len() == 1 && ms[0].route == Some(RouteKind::Direct)).then_some(())
    }))
    .expect("still direct");
    // A stops offering it too: retired; reached via a Mac.
    let r = a.last(&["machines", "direct", "--id", &ida, "--set", "off"]);
    assert_eq!(r["event"], "done", "{r}");
    rt.block_on(c.wait_for(TIMEOUT, |c| {
        let ms = c.machines();
        (box_slot(c).is_empty() && ms.len() == 1 && ms[0].route == Some(RouteKind::ViaHub))
            .then_some(())
    }))
    .expect("via a Mac");
    // B offers it again: back with B's control credential.
    let _ = b.last(&["machines", "direct", "--id", &idb, "--set", "on"]);
    rt.block_on(c.wait_for(TIMEOUT, |c| {
        let s = box_slot(c);
        let ms = c.machines();
        (s.len() == 1
            && s[0].permission == Permission::Control
            && ms[0].route == Some(RouteKind::Direct))
        .then_some(())
    }))
    .expect("direct again, control");
    c.shutdown();
}

#[test]
fn macs_that_are_each_others_machines_share_sources_and_do_not_collide_or_recurse() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _ctx = rt.enter();
    let w = World::new();
    // Both Macs run the app in its usual place, and each added the other
    // over ssh. A's device port is fixed (the one B's app also uses).
    let p = free_port_pair();
    let mut a = Mac::host(&w, "a", "maca");
    let mut b = Mac::host(&w, "b", "macb");
    a.direct_port = p;
    b.direct_port = 0;
    // "This Mac" on each, before the hub starts (Herdr is played by the
    // fake backend).
    for (m, name) in [(&a, "maca"), (&b, "macb")] {
        let r = m.last(&["machines", "add-local", "--even-without-herdr"]);
        assert_eq!(r["event"], "done", "{r}");
        let f = m.app_home().join("machines.json");
        let mut v: Value = serde_json::from_slice(&std::fs::read(&f).unwrap()).unwrap();
        let cmd = v["machines"][0]["bridge_command"].as_array_mut().unwrap();
        let i = cmd.iter().position(|x| x == "herdr").unwrap();
        cmd[i] = json!("fake");
        cmd.insert(i + 1, json!("--fake-world"));
        cmd.insert(i + 2, json!(w.world(name).to_str().unwrap()));
        std::fs::write(&f, serde_json::to_vec(&v).unwrap()).unwrap();
        // The app's "This Mac" is the user's one source in ~/.yahui.
        assert!(
            v["machines"][0]["state_dir"]
                .as_str()
                .unwrap()
                .ends_with(&format!("{name}-home/.yahui/state")),
            "{v}"
        );
    }
    let gwa = a.start();
    let gwb = b.start();
    b.listen(true, p);
    a.listen(true, 0);
    let a_this = a.online("this-mac")["link"]["machine_id"].clone();
    let b_this = b.online("this-mac")["link"]["machine_id"].clone();
    let src_b = source_pid(&w.yahui_dir("macb")).unwrap();

    let id_b_on_a = a.add("me@macb");
    let id_a_on_b = b.add("me@maca");
    // One source per Mac: the other Mac's bridge reaches the same one.
    assert_eq!(a.online(&id_b_on_a)["link"]["machine_id"], b_this);
    assert_eq!(b.online(&id_a_on_b)["link"]["machine_id"], a_this);
    assert_eq!(
        source_pid(&w.yahui_dir("macb")),
        Some(src_b),
        "no second source on B"
    );
    // Two hubs on B, two ports: B's app keeps the device port, the
    // machine hub (for A's devices) takes the next one.
    let mh = wait("B's machine hub listening", || {
        let s = machine_hub(&w, "macb")?;
        s["listening"]["bound"]
            .as_array()
            .filter(|b| !b.is_empty())
            .map(|b| b[0].as_str().unwrap().to_owned())
    });
    assert!(mh.ends_with(&format!(":{}", p + 1)), "{mh} (app on {p})");
    let app_b = owner_call(&b.app_home().join("run/hub.sock"), "hub.status").unwrap();
    assert!(
        app_b["listening"]["bound"][0]
            .as_str()
            .unwrap()
            .ends_with(&format!(":{p}")),
        "{app_b}"
    );
    // No loops: each app hub lists only its own machines; a machine hub
    // has only the other Mac's registry; app hubs hold none.
    let keys = |m: &Mac| -> Vec<String> {
        m.links()
            .iter()
            .map(|l| l["machine"]["id"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(keys(&a), ["this-mac".to_owned(), id_b_on_a.clone()]);
    assert_eq!(keys(&b), ["this-mac".to_owned(), id_a_on_b.clone()]);
    let replicas = |dir: PathBuf| -> Vec<String> {
        std::fs::read_dir(dir)
            .map(|rd| {
                rd.flatten()
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default()
    };
    wait("registries copied", || {
        (replicas(w.yahui_dir("macb").join("hub/replicas")) == [format!("{gwa}.json")]
            && replicas(w.yahui_dir("maca").join("hub/replicas")) == [format!("{gwb}.json")])
        .then_some(())
    });
    assert!(replicas(a.app_home().join("hub/replicas")).is_empty());
    assert!(replicas(b.app_home().join("hub/replicas")).is_empty());

    // A device paired with both Macs: two machines, each once.
    let pa = a.pair(&rt, "control");
    let pb = b.pair(&rt, "control");
    let c = client(vec![pa, pb]);
    rt.block_on(c.wait_for(TIMEOUT, |c| {
        let ms = c.machines();
        (ms.len() == 2 && ms.iter().all(|m| m.route == Some(RouteKind::Direct))).then_some(())
    }))
    .unwrap_or_else(|| panic!("{:?}", json!(c.machines())));
    c.shutdown();

    // B's app hub stops (Settings › Hub › Stop, or replaced by a new app):
    // the source A uses keeps running, and so does the machine hub.
    let mh_pid = machine_hub(&w, "macb").unwrap()["pid"].clone();
    assert_eq!(b.last(&["hub-ctl", "stop"])["was_running"], true);
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(
        source_pid(&w.yahui_dir("macb")),
        Some(src_b),
        "B's source still runs for A"
    );
    a.online(&id_b_on_a);
    // A new app on B (another version) starts: it replaces only its own hub.
    b.version = Some("0.0.9 (cccccccccccc)".into());
    b.start();
    b.version = None;
    b.start(); // and back: replaced again, still only its own hub
    assert_eq!(
        machine_hub(&w, "macb").unwrap()["pid"],
        mh_pid,
        "the machine hub was not touched"
    );
    assert_eq!(source_pid(&w.yahui_dir("macb")), Some(src_b));
    b.online("this-mac");

    // A removes B, with its files: B's app keeps its source and state.
    let done = a.last(&[
        "machines",
        "remove",
        "--id",
        &id_b_on_a,
        "--delete-remote-files",
    ]);
    assert_eq!(done["event"], "done", "{done}");
    assert!(machine_hub(&w, "macb").is_none(), "B's machine hub stopped");
    assert!(
        w.yahui_dir("macb").join("state").is_dir(),
        "B's source state kept"
    );
    assert_eq!(
        source_pid(&w.yahui_dir("macb")),
        Some(src_b),
        "B's source still runs"
    );
    assert_eq!(b.online("this-mac")["link"]["machine_id"], b_this);
}

// --- This Mac on the shared source: an older app's entry, an older or newer gateway there ---------

/// A Mac whose app is in its usual place on machine `machine` (it shares
/// that machine's `~/.yahui`), playing `version`.
fn host_v(w: &World, name: &str, machine: &str, version: Option<&str>) -> Mac {
    let mut m = Mac::new(w, name, version, None);
    m.home_env = w.root().join(format!("{machine}-home"));
    m.app_home = None;
    m
}

/// A gateway in `dir` that reports `version` (and `manage`), as another Mac's would.
fn other_build(dir: &Path, version: &str, build_number: &str, manage: Option<&str>) {
    std::fs::create_dir_all(dir).unwrap();
    let m = manage
        .map(|m| format!(" YAHUI_GATEWAY_TEST_MANAGE='{m}'"))
        .unwrap_or_default();
    let script = format!(
        "#!/bin/sh\nexec env YAHUI_GATEWAY_TEST_VERSION='{version}' YAHUI_GATEWAY_TEST_BUILD_NUMBER={build_number}{m} '{}' \"$@\"\n",
        gateway().display()
    );
    let p = dir.join("yahui-gateway");
    std::fs::write(&p, script).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// Starts a source with `exe` (its bridge starts it and returns) and returns its pid.
fn start_source(exe: &Path, world: &Path, state: &Path, socket: &Path) -> i32 {
    std::fs::create_dir_all(socket.parent().unwrap()).unwrap();
    std::fs::set_permissions(
        socket.parent().unwrap(),
        std::fs::Permissions::from_mode(0o700),
    )
    .unwrap();
    let _ = Command::new(exe)
        .args(["bridge", "--backend", "fake", "--fake-world"])
        .arg(world)
        .arg("--state-dir")
        .arg(state)
        .arg("--socket")
        .arg(socket)
        .env_remove("YAHUI_GATEWAY_TEST_VERSION")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap();
    wait("the source started", || {
        std::fs::read_to_string(state.join("lock"))
            .ok()?
            .trim()
            .parse::<i32>()
            .ok()
            .filter(|p| alive(*p))
    })
}

/// This Mac's entry with the fake backend (Herdr is played by it).
fn this_mac_with_fake(m: &Mac, w: &World, machine: &str) -> Value {
    let r = m.last(&["machines", "add-local", "--even-without-herdr"]);
    assert_eq!(r["event"], "done", "{r}");
    let f = m.app_home().join("machines.json");
    let mut v: Value = serde_json::from_slice(&std::fs::read(&f).unwrap()).unwrap();
    let cmd = v["machines"][0]["bridge_command"].as_array_mut().unwrap();
    let i = cmd.iter().position(|x| x == "herdr").unwrap();
    cmd[i] = json!("fake");
    cmd.insert(i + 1, json!("--fake-world"));
    cmd.insert(i + 2, json!(w.world(machine).to_str().unwrap()));
    std::fs::write(&f, serde_json::to_vec(&v).unwrap()).unwrap();
    v
}

#[test]
fn an_older_apps_this_mac_and_an_older_shared_source_become_one_upgraded_source() {
    let w = World::new();
    let b = host_v(&w, "b", "macb", None);
    let d = w.yahui_dir("macb");
    // Another Mac installed an older gateway in ~/.yahui and its source runs.
    other_build(&d, "0.0.0 (000000000000)", "19700101.0000", None);
    let old_shared = start_source(
        &d.join("yahui-gateway"),
        &w.world("macb"),
        &d.join("state"),
        &d.join("run/source.sock"),
    );
    // The older app's own This Mac: its source under the app's folder.
    let app = b.app_home();
    let old_private = start_source(
        &gateway(),
        &w.world("macb"),
        &app.join("mac/state"),
        &app.join("run/mac.sock"),
    );
    let mut v = this_mac_with_fake(&b, &w, "macb");
    let e = &mut v["machines"][0];
    e["label"] = json!("My Mac");
    e["state_dir"] = json!(app.join("mac/state").to_str().unwrap());
    e["bridge_command"] = json!([
        "{self}",
        "bridge",
        "--backend",
        "fake",
        "--fake-world",
        w.world("macb").to_str().unwrap(),
        "--state-dir",
        app.join("mac/state").to_str().unwrap(),
        "--cache-dir",
        app.join("mac/cache").to_str().unwrap(),
        "--socket",
        app.join("run/mac.sock").to_str().unwrap(),
    ]);
    std::fs::write(app.join("machines.json"), serde_json::to_vec(&v).unwrap()).unwrap();

    b.start();
    let link = b.online("this-mac");
    // One source, upgraded: this app's gateway in ~/.yahui (the old one kept as .prev).
    let ours = Command::new(gateway())
        .arg("build-info")
        .env_clear()
        .output()
        .unwrap();
    let ours: Value = serde_json::from_slice(&ours.stdout).unwrap();
    assert_eq!(installed(&w, "macb")["version"], ours["version"]);
    assert!(d.join("yahui-gateway.prev").is_file());
    assert!(!alive(old_shared), "the older shared source was stopped");
    assert!(!alive(old_private), "the old private source was stopped");
    let now = source_pid(&d).unwrap();
    assert!(alive(now) && now != old_shared);
    // The entry: same id and name, the shared source, the backend kept.
    let e = b.machine("this-mac");
    assert_eq!(e["label"], "My Mac");
    assert!(
        e["state_dir"]
            .as_str()
            .unwrap()
            .ends_with("macb-home/.yahui/state"),
        "{e}"
    );
    let cmd: Vec<String> = serde_json::from_value(e["bridge_command"].clone()).unwrap();
    assert_eq!(cmd[1], "local-bridge", "{cmd:?}");
    assert!(cmd.iter().any(|a| a == "fake"), "{cmd:?}");
    assert!(
        !cmd.iter()
            .any(|a| a.contains("mac/state") || a.contains("mac.sock")),
        "{cmd:?}"
    );
    // The shared source already had a state: the old private one stays on disk, unused.
    assert!(app.join("mac/state").is_dir());
    assert!(link["link"]["machine_id"].is_string());
}

#[test]
fn a_newer_gateway_in_the_shared_source_that_refuses_this_app_is_left_alone() {
    let w = World::new();
    let b = host_v(&w, "b", "macb", None);
    let d = w.yahui_dir("macb");
    other_build(&d, "9.9.9 (fffffffffff0)", "99991231.2359", Some("99-99"));
    let before = std::fs::read(d.join("yahui-gateway")).unwrap();
    this_mac_with_fake(&b, &w, "macb");
    b.start();
    let said = wait("This Mac says a newer Yahui is there", || {
        b.links()
            .into_iter()
            .find(|m| m["machine"]["id"] == "this-mac")
            .filter(|m| {
                m.to_string()
                    .contains("This Mac runs a newer Yahui (9.9.9)")
            })
    });
    assert!(
        said.to_string().contains("Update Yahui on this Mac."),
        "{said}"
    );
    assert_eq!(
        std::fs::read(d.join("yahui-gateway")).unwrap(),
        before,
        "nothing replaced"
    );
    assert!(!d.join("yahui-gateway.prev").exists());
    assert!(
        source_pid(&d).is_none_or(|p| !alive(p)),
        "no source started"
    );
}

#[test]
fn a_newer_app_on_a_managed_mac_updates_the_shared_source_and_the_other_mac_reconnects() {
    let w = World::new();
    // A (older) manages B over ssh: its gateway and source in B's ~/.yahui.
    let a = Mac::new(&w, "a", Some("0.0.3 (aaaaaaaaaaaa)"), None);
    a.start();
    let id = a.add("me@macb");
    let first = a.online(&id)["link"]["machine_id"].clone();
    let d = w.yahui_dir("macb");
    assert_eq!(installed(&w, "macb")["version"], "0.0.3 (aaaaaaaaaaaa)");
    let src0 = source_pid(&d).unwrap();
    // B's own app, newer, starts with This Mac on the same source.
    let b = host_v(&w, "b", "macb", Some("0.0.5 (bbbbbbbbbbbb)"));
    this_mac_with_fake(&b, &w, "macb");
    b.start();
    let b_this = b.online("this-mac")["link"]["machine_id"].clone();
    assert_eq!(
        installed(&w, "macb")["version"],
        "0.0.5 (bbbbbbbbbbbb)",
        "updated once, by the newer app"
    );
    assert!(!alive(src0), "the older source stopped");
    let src1 = source_pid(&d).unwrap();
    assert!(alive(src1));
    assert_eq!(b_this, first, "one source, one machine id");
    // A reconnects by itself to the new source (and leaves the newer gateway as it is).
    wait("A reconnects to B's updated source", || {
        a.links().into_iter().find(|m| {
            m["machine"]["id"] == id
                && m["link"]["connection"] == "online"
                && m["link"]["machine_id"] == b_this
        })
    });
    assert_eq!(
        installed(&w, "macb")["version"],
        "0.0.5 (bbbbbbbbbbbb)",
        "not replaced back"
    );
    assert_eq!(source_pid(&d), Some(src1), "still one source");
}
