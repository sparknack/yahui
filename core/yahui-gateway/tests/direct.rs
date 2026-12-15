//! Step 2 (docs/02-gateway/02.07): a paired device reaches a machine
//! directly, through the machine's own hub, with the device key the Mac
//! registered. Through real hubs on loopback, a fake ssh and the fake
//! backend: the Mac copies the registry to the machine (and catches up a
//! machine that was offline), the device learns the machine directory and
//! prefers the direct route, sees one machine for both routes, switches
//! between them, keeps the machine when the Mac's hub is down, and the
//! machine enforces revocation and read-only permission itself.

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use yahui_client::route::RouteKind;
use yahui_client::{Client, ClientOptions, ConnectOptions, Connection, Invite};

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

/// Looks again until `done` holds for what `look` returns; fails with the
/// last value seen.
fn wait_until(what: &str, mut look: impl FnMut() -> Value, done: impl Fn(&Value) -> bool) -> Value {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        let v = look();
        if done(&v) {
            return v;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {what}: {v}"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// A fake ssh (as in app_hub.rs) that fails like an unreachable host while
/// `$FAKE_BLOCK` exists.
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
if [ -e "$FAKE_BLOCK" ]; then echo "ssh: connect to host box port 22: Connection refused" >&2; exit 255; fi
cmd=$(printf '%s' "$cmd" | sed "s|--backend herdr|--backend fake --fake-world $FAKE_WORLD|")
HOME="$FAKE_REMOTE_HOME" exec /bin/sh -c "$cmd"
"#;

struct World {
    dir: tempfile::TempDir,
    _herdr: std::os::unix::net::UnixListener,
}

impl World {
    fn new() -> World {
        let dir = tempfile::Builder::new().prefix("ydir").tempdir().unwrap();
        let root = dir.path().to_owned();
        let bin = root.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("ssh"), FAKE_SSH).unwrap();
        std::fs::set_permissions(bin.join("ssh"), std::fs::Permissions::from_mode(0o755)).unwrap();
        let payloads = root.join("payloads");
        std::fs::create_dir_all(&payloads).unwrap();
        for arch in ["x86_64", "aarch64"] {
            std::fs::copy(
                gateway(),
                payloads.join(format!("yahui-gateway-linux-{arch}")),
            )
            .unwrap();
        }
        std::fs::create_dir_all(root.join("mac-home")).unwrap();
        // Herdr "runs" on the remote (its socket answers; the fake backend serves).
        let herdr_dir = root.join("remote-home/.config/herdr");
        std::fs::create_dir_all(&herdr_dir).unwrap();
        let herdr = std::os::unix::net::UnixListener::bind(herdr_dir.join("herdr.sock")).unwrap();
        World { dir, _herdr: herdr }
    }
    fn root(&self) -> &Path {
        self.dir.path()
    }
    fn home(&self) -> PathBuf {
        self.root().join("app")
    }
    fn remote_dir(&self) -> PathBuf {
        self.root().join("remote-home/.yahui")
    }
    fn env(&self, c: &mut Command) {
        c.env_clear()
            .env("HOME", self.root().join("mac-home"))
            .env("PATH", std::env::var("PATH").unwrap_or_default())
            .env("YAHUI_SSH", self.root().join("bin/ssh"))
            .env("YAHUI_PAYLOAD_DIR", self.root().join("payloads"))
            .env("FAKE_REMOTE_HOME", self.root().join("remote-home"))
            .env("FAKE_WORLD", self.root().join("world.json"))
            .env("FAKE_BLOCK", self.root().join("block"))
            .env("YAHUI_NO_TAILSCALE", "1")
            .env("YAHUI_GATEWAY_TEST_LOOPBACK", "1")
            .env("YAHUI_GATEWAY_TEST_DIRECT_PORT", "0")
            .env("YAHUI_GATEWAY_TEST_SYNC_MS", "300")
            .env("YAHUI_LOG", "debug");
    }
    fn run(&self, args: &[&str]) -> Vec<Value> {
        let mut c = Command::new(gateway());
        self.env(&mut c);
        c.args(args)
            .arg("--home")
            .arg(self.home())
            .stdin(Stdio::null());
        let out = c.output().unwrap();
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect()
    }
    fn last(&self, args: &[&str]) -> Value {
        self.run(args).pop().unwrap_or(Value::Null)
    }
    fn machines_file(&self) -> Value {
        serde_json::from_slice(&std::fs::read(self.home().join("machines.json")).unwrap()).unwrap()
    }
    /// The machine's `direct` entry once enabled.
    fn direct(&self) -> Value {
        wait("the machine's direct entry", || {
            let d = self.machines_file()["machines"][0]["direct"].clone();
            (d["enabled"] == true).then_some(d)
        })
    }
    fn block_ssh(&self, on: bool) {
        let p = self.root().join("block");
        if on {
            std::fs::write(p, "").unwrap();
        } else {
            let _ = std::fs::remove_file(p);
        }
    }
    /// Pairs a device with the Mac's hub (`pair`, then the library).
    fn pair(&self, rt: &tokio::runtime::Runtime, permission: &str) -> Invite {
        let mut c = Command::new(gateway());
        self.env(&mut c);
        let mut p = c
            .args(["pair", "--permission", permission, "--home"])
            .arg(self.home())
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

impl Drop for World {
    fn drop(&mut self) {
        let _ = self.run(&["hub-ctl", "stop"]);
        let rd = self.remote_dir();
        let _ = Command::new(gateway())
            .args(["machine-hub", "stop", "--home"])
            .arg(&rd)
            .output();
        let _ = Command::new(gateway())
            .args(["stop", "--state-dir"])
            .arg(rd.join("state"))
            .output();
        if std::thread::panicking() {
            for l in ["app/logs/hub.log", "remote-home/.yahui/hub.log"] {
                eprintln!(
                    "===== {l} =====\n{}",
                    std::fs::read_to_string(self.root().join(l)).unwrap_or_default()
                );
            }
        }
    }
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

/// Waits until the client shows exactly one machine, reachable by `kind`.
fn route_is(rt: &tokio::runtime::Runtime, c: &Client, kind: RouteKind) -> Value {
    let r = rt.block_on(c.wait_for(TIMEOUT, |c| {
        let ms = c.machines();
        (ms.len() == 1 && ms[0].reachable && ms[0].route == Some(kind)).then(|| json!(ms[0]))
    }));
    r.unwrap_or_else(|| {
        panic!(
            "expected one machine via {kind:?}, got {:?}",
            json!(c.machines())
        )
    })
}

/// The Mac with its hub, devices allowed, one machine added over ssh.
fn setup(rt: &tokio::runtime::Runtime) -> (World, String) {
    let w = World::new();
    assert_eq!(w.last(&["hub-ctl", "start"])["event"], "ready");
    let s = w.last(&["hub-ctl", "listen", "--on", "--port", "0"]);
    assert_eq!(s["listening"]["enabled"], true, "{s}");
    let done = w.last(&["machines", "add", "--target", "me@box"]);
    assert_eq!(done["event"], "done", "{done}");
    let id = done["machine"]["id"].as_str().unwrap().to_owned();
    let _ = rt;
    (w, id)
}

#[test]
fn the_device_prefers_the_machine_directly_and_keeps_it_without_the_mac() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _ctx = rt.enter();
    let (w, _id) = setup(&rt);
    let inv = w.pair(&rt, "control");
    let direct = w.direct();
    assert_ne!(
        direct["gateway_id"],
        json!(inv.gateway_id),
        "the machine has its own identity"
    );
    // Its registry copy holds the device's public key only.
    let replicas = w.remote_dir().join("hub/replicas");
    let copied: String = std::fs::read_dir(&replicas)
        .unwrap()
        .flatten()
        .map(|e| std::fs::read_to_string(e.path()).unwrap())
        .collect();
    assert!(copied.contains(&inv.device_id));
    assert!(!copied.contains(&inv.device_key));
    // The Mac's record of the sync: written after the direct entry.
    let state = wait_until(
        "the Mac's record of the machine's sync",
        || w.last(&["devices", "list"]),
        |s| {
            let m = s["machines"].as_object().and_then(|m| m.values().next());
            m.and_then(|m| m["revision"].as_u64())
                .is_some_and(|r| r >= 1)
        },
    );
    let m = state["machines"]
        .as_object()
        .unwrap()
        .values()
        .next()
        .unwrap();
    assert!(m["error"].is_null(), "{state}");

    // The device: one machine, two routes, the direct one selected.
    let c = client(vec![inv.clone()]);
    let mv = route_is(&rt, &c, RouteKind::Direct);
    assert_eq!(mv["routes"].as_array().unwrap().len(), 2, "{mv}");
    assert_eq!(
        c.hub_invites().len(),
        2,
        "the machine's hub is kept as a credential"
    );
    let mid: yahui_protocol::MachineId = serde_json::from_value(mv["id"].clone()).unwrap();
    c.watch_catalog(&mid);
    rt.block_on(c.wait_for(TIMEOUT, |c| c.catalog(&mid).filter(|v| !v.stale)))
        .expect("the catalog through the direct route");
    // The Mac hears how the device reaches the machine. It keeps the last
    // report: one made while the machine was still reached through the Mac
    // is shown until the direct one arrives.
    wait_until(
        "the direct route among the device's routes on the Mac",
        || w.last(&["devices", "list"])["devices"][0]["connections"][0]["routes"].clone(),
        |r| r[0]["route"] == "direct",
    );

    // The machine's hub goes away: via the Mac, same machine, no duplicate.
    let rd = w.remote_dir();
    let out = Command::new(gateway())
        .args(["machine-hub", "stop", "--home"])
        .arg(&rd)
        .output()
        .unwrap();
    assert!(out.status.success());
    route_is(&rt, &c, RouteKind::ViaHub);
    rt.block_on(c.wait_for(TIMEOUT, |c| c.catalog(&mid).filter(|v| !v.stale)))
        .expect("the catalog via the Mac");
    // The Mac brings it back on its next look (the link came back? no:
    // ask it as the Mac would after a reboot of the machine).
    let reg = std::fs::read(w.home().join("hub/devices.json")).unwrap();
    let gw = w.last(&["hub-ctl", "status"])["gateway_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let mut sync = Command::new(gateway());
    w.env(&mut sync);
    let mut sync = sync
        .env("HOME", w.root().join("remote-home"))
        .args(["machine-hub", "sync", "--backend", "fake", "--fake-world"])
        .arg(w.root().join("world.json"))
        .args(["--manager", &gw, "--listen", "on", "--port", "0", "--home"])
        .arg(&rd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    sync.stdin.take().unwrap().write_all(&reg).unwrap();
    let out = sync.wait_with_output().unwrap();
    let v: Value =
        serde_json::from_slice(out.stdout.split(|b| *b == b'\n').next().unwrap()).unwrap();
    assert_eq!(v["event"], "synced", "{v}");
    // The machine's new port reaches the device through the Mac's directory
    // once the Mac syncs again; meanwhile its hello addresses are old. Make
    // the Mac look again by changing what it must give (a new registry revision).
    let _ = w.pair(&rt, "read");
    route_is(&rt, &c, RouteKind::Direct);

    // The Mac's hub stops: the machine stays, reached directly; the machine's
    // hub survived the ssh session ending.
    assert_eq!(w.last(&["hub-ctl", "stop"])["was_running"], true);
    let mv = route_is(&rt, &c, RouteKind::Direct);
    assert!(
        mv["routes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["kind"] == "direct" && r["hub_online"] == true),
        "{mv}"
    );
    rt.block_on(c.wait_for(TIMEOUT, |c| c.catalog(&mid).filter(|v| !v.stale)))
        .expect("the catalog without the Mac");
    // A new client with only the saved credentials, the Mac still down.
    let saved = c.hub_invites();
    c.shutdown();
    let c2 = client(saved);
    route_is(&rt, &c2, RouteKind::Direct);
    c2.shutdown();
}

#[test]
fn revocation_reaches_an_offline_machine_and_permissions_hold_there() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let (w, _id) = setup(&rt);
    let phone = w.pair(&rt, "control");
    let viewer = w.pair(&rt, "read");
    let direct = w.direct();
    let machine_hub = |inv: &Invite| Invite {
        gateway_id: direct["gateway_id"].as_str().unwrap().to_owned(),
        cert_sha256: direct["cert_sha256"].as_str().unwrap().to_owned(),
        addresses: serde_json::from_value(direct["addresses"].clone()).unwrap(),
        manager: inv.gateway_id.clone(),
        ..inv.clone()
    };
    // Wait for the registry with both devices to be there.
    wait("both devices on the machine", || {
        rt.block_on(Connection::connect(&machine_hub(&viewer), &opts()))
            .ok()
    });
    // A read device is refused control by the machine itself.
    let (rc, _n) = rt
        .block_on(Connection::connect(&machine_hub(&viewer), &opts()))
        .unwrap();
    assert_eq!(rc.hello["permission"], "read");
    let mid = wait("the machine listed by its own hub", || {
        let v = rt.block_on(rc.request("machines.watch", json!({}))).ok()?;
        v["snapshot"]["machines"][0]["id"]
            .as_str()
            .map(str::to_owned)
    });
    let e = rt
        .block_on(rc.request(
            "command.submit",
            json!({"machine_id": mid, "command_id": "c1", "kind": "workspace.create", "input": {}}),
        ))
        .unwrap_err();
    assert_eq!(e.code().as_deref(), Some("forbidden"));

    // The machine goes offline for the Mac (ssh fails; the Mac's hub is
    // restarted so its link cannot come back), and the Mac revokes the phone.
    let (pc, _pn) = rt
        .block_on(Connection::connect(&machine_hub(&phone), &opts()))
        .unwrap();
    w.block_ssh(true);
    assert_eq!(w.last(&["hub-ctl", "stop"])["was_running"], true);
    assert_eq!(w.last(&["hub-ctl", "start"])["event"], "ready");
    let r = w.last(&["devices", "revoke", "--id", phone.device_id.as_str()]);
    assert_eq!(r["event"], "revoked", "{r}");
    std::thread::sleep(Duration::from_secs(2));
    // Not synced yet: the machine still accepts the phone.
    assert!(!pc.is_closed(), "the offline machine does not know yet");
    // The link comes back: the Mac catches the machine up; the phone is dropped there.
    w.block_ssh(false);
    rt.block_on(async {
        tokio::time::timeout(TIMEOUT, pc.closed())
            .await
            .expect("dropped once the machine synced")
    });
    let e = rt
        .block_on(Connection::connect(&machine_hub(&phone), &opts()))
        .err()
        .unwrap();
    assert_eq!(
        e.api().map(|a| a.code.as_str().to_owned()).as_deref(),
        Some("device_revoked"),
        "{e}"
    );
    // The viewer is unaffected.
    assert!(rt
        .block_on(Connection::connect(&machine_hub(&viewer), &opts()))
        .is_ok());
}
