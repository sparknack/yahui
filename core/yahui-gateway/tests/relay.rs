//! Step 3 (docs/02-gateway/02.08-relay.md): the relay. Real hubs (the
//! Mac's `app-hub` and a machine's `machine-hub`, reached over a fake ssh,
//! fake backend), the real client library and the in-process test relay
//! (`yahui_relay::server`, the same protocol as the Worker): the Mac sets
//! the relay up and gives it to its machine and its devices; a device
//! prefers direct routes, falls back to the relay when they die, keeps
//! the machine through the relay with the Mac's hub down, and returns to
//! a direct route when one answers again. The relay sees TLS records only.
//! Rotation moves everyone to a new credential and the old one stops
//! working; a relay restart is survived by listeners and devices. With
//! `YAHUI_TEST_RELAY_SERVE` the test relay is `yahui-gateway relay serve`
//! as a process; the self-hosted kit's flow runs the kit's own gateway.

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use yahui_client::route::RouteKind;
use yahui_client::{Client, ClientOptions, ConnectError, ConnectOptions, Connection, Invite};
use yahui_relay::server::TestRelay;

const TIMEOUT: Duration = Duration::from_secs(60);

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

/// The fake ssh of direct.rs.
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
cmd=$(printf '%s' "$cmd" | sed -e "s| bridge | bridge --backend fake --fake-world $FAKE_WORLD |" -e "s| machine-hub sync | machine-hub sync --backend fake --fake-world $FAKE_WORLD |")
HOME="$FAKE_REMOTE_HOME" exec /bin/sh -c "$cmd"
"#;

struct World {
    dir: tempfile::TempDir,
    _herdr: std::os::unix::net::UnixListener,
}

impl World {
    fn new() -> World {
        let dir = tempfile::Builder::new().prefix("yrel").tempdir().unwrap();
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
            .env("YAHUI_NO_TAILSCALE", "1")
            .env("YAHUI_GATEWAY_TEST_LOOPBACK", "1")
            .env("YAHUI_GATEWAY_TEST_DIRECT_PORT", "0")
            .env("YAHUI_GATEWAY_TEST_SYNC_MS", "300")
            // The checkout's Worker project, wherever the build directory is (the Mac's
            // test set-up builds outside the checkout, so the gateway's own search misses it).
            .env(
                "YAHUI_RELAY_PROJECT",
                Path::new(env!("CARGO_MANIFEST_DIR")).join("../../relay/cloudflare"),
            )
            .env("YAHUI_LOG", "debug");
        if let Some(ca) = std::env::var_os("YAHUI_RELAY_TEST_CA") {
            // A local relay behind Caddy's internal CA (test-local.sh).
            c.env("YAHUI_RELAY_TEST_CA", ca);
        }
        if let Ok(t) = std::env::var("YAHUI_TEST_WORKER_TOKEN") {
            // Only read by `relay setup` (debug builds): the credential the
            // local Worker was started with.
            c.env("YAHUI_GATEWAY_TEST_RELAY_TOKEN", t);
        }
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
    fn machine(&self) -> Value {
        let f: Value =
            serde_json::from_slice(&std::fs::read(self.home().join("machines.json")).unwrap())
                .unwrap();
        f["machines"][0].clone()
    }
    /// The pairing payload text (`pair`; the process is left to the caller).
    fn pairing(&self) -> (String, std::process::Child) {
        let (text, p, _) = self.pairing_followed();
        (text, p)
    }
    /// [`World::pairing`] with the rest of `pair`'s output.
    fn pairing_followed(
        &self,
    ) -> (
        String,
        std::process::Child,
        BufReader<std::process::ChildStdout>,
    ) {
        let mut c = Command::new(gateway());
        self.env(&mut c);
        let mut p = c
            .args(["pair", "--permission", "control", "--home"])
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
        (text, p, out)
    }
    fn pair(&self, rt: &tokio::runtime::Runtime, name: &str) -> Invite {
        let (text, mut p) = self.pairing();
        let inv = rt
            .block_on(yahui_client::pair(&text, name, "iPhone", &opts()))
            .unwrap();
        let _ = p.wait();
        inv
    }
    /// The Mac's relay as the hub reports it.
    fn relay_state(&self) -> Value {
        self.last(&["hub-ctl", "status"])["relay"].clone()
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
        relay_delay: Duration::from_millis(400),
        direct_probe: Duration::from_millis(1000),
        ..ConnectOptions::default()
    }
}

fn client(invites: Vec<Invite>) -> Client {
    Client::start(
        invites,
        ClientOptions {
            connect: opts(),
            reconnect_base: Duration::from_millis(50),
            reconnect_max: Duration::from_millis(500),
            discovery_limit: Duration::from_secs(2),
            ..ClientOptions::default()
        },
    )
}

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

fn catalog(rt: &tokio::runtime::Runtime, c: &Client, mv: &Value, what: &str) {
    let mid: yahui_protocol::MachineId = serde_json::from_value(mv["id"].clone()).unwrap();
    c.watch_catalog(&mid);
    rt.block_on(c.wait_for(TIMEOUT, |c| c.catalog(&mid).filter(|v| !v.stale)))
        .unwrap_or_else(|| panic!("the catalog {what}"));
}

/// The Mac's hub listening, one machine over ssh, the relay set up and
/// its credential accepted by the relay (the owner's `secret put`).
/// The in-process relay, or the real Worker run locally by workerd
/// (`relay/cloudflare/test-local.sh`; its credential is fixed at start).
enum Relay {
    Test(TestRelay),
    Worker(String),
}

impl Relay {
    fn url(&self) -> String {
        match self {
            Relay::Test(r) => r.url(),
            Relay::Worker(u) => u.clone(),
        }
    }
    fn set_hashes(&self, h: Vec<String>) {
        if let Relay::Test(r) = self {
            r.set_hashes(h)
        }
    }
    fn test(&self) -> &TestRelay {
        match self {
            Relay::Test(r) => r,
            Relay::Worker(_) => panic!("the in-process relay only"),
        }
    }
}

fn setup(rt: &tokio::runtime::Runtime) -> (World, TestRelay, String) {
    let relay = rt
        .block_on(TestRelay::start("127.0.0.1:0".parse().unwrap(), vec![]))
        .unwrap();
    let (w, relay, id) = setup_on(Relay::Test(relay));
    match relay {
        Relay::Test(r) => (w, r, id),
        Relay::Worker(_) => unreachable!(),
    }
}

fn setup_on(relay: Relay) -> (World, Relay, String) {
    let w = World::new();
    assert_eq!(w.last(&["hub-ctl", "start"])["event"], "ready");
    let s = w.last(&["hub-ctl", "listen", "--on", "--port", "0"]);
    assert_eq!(s["listening"]["enabled"], true, "{s}");
    let done = w.last(&["machines", "add", "--target", "me@box"]);
    assert_eq!(done["event"], "done", "{done}");
    let id = done["machine"]["id"].as_str().unwrap().to_owned();

    // Before the first deploy: the credential is made and only its hash
    // goes into the secrets file the cf commands name.
    let pre = w.last(&["relay", "prepare"]);
    assert_eq!(pre["pending"], true, "{pre}");
    let file = pre["secrets_file"].as_str().unwrap().to_owned();
    // The commands run in the owner's relay folder (a copy of the project
    // this gateway carries, here the checkout's), with the pinned cf.
    let dir = pre["project_dir"].as_str().unwrap().to_owned();
    assert!(dir.ends_with("/relay/cloudflare"), "{pre}");
    for f in [
        "package.json",
        "package-lock.json",
        "cloudflare.config.ts",
        "src/index.js",
        "src/auth.js",
    ] {
        assert!(std::path::Path::new(&dir).join(f).is_file(), "{f} copied");
    }
    assert!(!std::path::Path::new(&dir).join("node_modules").exists());
    assert_eq!(
        pre["deploy_command"].as_str().unwrap(),
        format!("cd '{dir}' && ./node_modules/.bin/cf deploy --secrets-file '{file}'")
    );
    assert_eq!(
        pre["install_command"].as_str().unwrap(),
        format!("cd '{dir}' && npm ci")
    );
    assert!(pre["dry_run_command"].as_str().unwrap().ends_with(&format!(
        "./node_modules/.bin/cf deploy --dry-run --secrets-file '{file}'"
    )));
    let secrets: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    let hash = secrets["RELAY_TOKEN_SHA256"].as_str().unwrap().to_owned();
    assert_eq!(hash.len(), 64, "{secrets}");
    // Before the relay knows the credential: the hub's listener is refused.
    let r = w.last(&["relay", "setup", "--url", &relay.url()]);
    assert_eq!(r["event"], "relay", "{r}");
    assert_eq!(r["pending"], false, "{r}");
    assert_eq!(
        r["credential_sha256"].as_str(),
        Some(hash.as_str()),
        "the prepared credential"
    );
    if let Relay::Test(_) = relay {
        let check = w.last(&["relay", "check"]);
        assert_eq!(check["credential_accepted"], false, "{check}");
        wait("the listener refused", || {
            (w.relay_state()["state"] == "unauthorized").then_some(())
        });
    }
    // The owner puts the hash into the Worker.
    relay.set_hashes(vec![hash]);
    let check = w.last(&["relay", "check"]);
    assert_eq!(check["credential_accepted"], true, "{check}");
    assert_eq!(check["protocol"], 1, "{check}");
    wait("the Mac's hub on the relay", || {
        (w.relay_state()["state"] == "connected").then_some(())
    });
    // The machine gets the relay with its own id, and listens there.
    wait("the machine on the relay", || {
        let m = w.machine();
        let rid = m["direct"]["relay_id"].as_str()?;
        (Some(rid) == m["relay_id"].as_str()).then_some(())
    });
    wait("the machine's listener connected", || {
        let st = w.last(&["devices", "list"]);
        (st["machines"][&id]["relay_state"] == "connected").then_some(())
    });
    (w, relay, id)
}

/// Whether `frames` look like TLS and carry none of `secrets`.
fn only_ciphertext(frames: &[Vec<u8>], secrets: &[&str]) {
    assert!(!frames.is_empty());
    let all: Vec<u8> = frames.concat();
    for s in secrets {
        assert!(
            !all.windows(s.len()).any(|w| w == s.as_bytes()),
            "the relay saw {s:?} in clear"
        );
    }
    // Every session starts with a TLS handshake record (ClientHello or
    // ServerHello: 0x16 0x03 0x0{1,3}).
    let hello = frames
        .iter()
        .filter(|f| f.len() > 5 && f[0] == 0x16 && f[1] == 0x03)
        .count();
    assert!(hello >= 2, "TLS handshakes through the relay");
    // Coalesced messages stay within the bound.
    assert!(frames.iter().all(|f| f.len() <= 64 * 1024 + 64));
}

#[test]
fn the_device_falls_back_to_the_relay_keeps_the_machine_without_the_mac_and_comes_back() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _ctx = rt.enter();
    let relay = rt
        .block_on(TestRelay::start("127.0.0.1:0".parse().unwrap(), vec![]))
        .unwrap();
    let (w, relay, id) = setup_on(Relay::Test(relay));
    fallback(&rt, &w, &relay, &id);
}

/// The same through the real Worker (workerd), when test-local.sh runs it.
#[test]
fn the_same_through_the_local_worker() {
    let Ok(url) = std::env::var("YAHUI_TEST_WORKER_URL") else {
        eprintln!("skipped: no local Worker (relay/cloudflare/test-local.sh)");
        return;
    };
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _ctx = rt.enter();
    let (w, relay, id) = setup_on(Relay::Worker(url));
    fallback(&rt, &w, &relay, &id);
}

fn fallback(rt: &tokio::runtime::Runtime, w: &World, relay: &Relay, id: &str) {
    let id = id.to_owned();

    // The QR code carries no long-term secret (the relay's URL and a
    // rendezvous ticket at most, never the credential or the hub's relay
    // id); the device gets the relay in the claim result, once paired.
    let (text, mut p) = w.pairing();
    let rid = w.relay_state()["relay_id"].as_str().unwrap().to_owned();
    let raw = String::from_utf8(
        base64::Engine::decode(
            &base64::engine::general_purpose::URL_SAFE_NO_PAD,
            text.strip_prefix(yahui_protocol::pairing::PAYLOAD_PREFIX)
                .unwrap(),
        )
        .unwrap(),
    )
    .unwrap();
    assert!(!raw.contains(&rid), "{raw}");
    let inv = rt
        .block_on(yahui_client::pair(&text, "Phone", "iPhone", &opts()))
        .unwrap();
    let _ = p.wait();
    let r = inv.relay.clone().expect("the relay, after pairing");
    assert_eq!(
        (r.url.as_str(), r.relay_id.as_str()),
        (relay.url().as_str(), rid.as_str())
    );

    // Direct routes win while they work.
    let c = client(vec![inv.clone()]);
    let mv = route_is(rt, &c, RouteKind::Direct);
    catalog(rt, &c, &mv, "directly");
    assert!(
        c.hub_invites().iter().all(|i| i.relay.is_some()),
        "every hub has the relay"
    );

    // Nothing listens for devices any more (the Mac and the machine): the
    // device falls back to the machine over the relay (slot 3).
    assert_eq!(
        w.last(&["machines", "direct", "--id", &id, "--set", "off"])["event"],
        "done"
    );
    let s = w.last(&["hub-ctl", "listen", "--off"]);
    assert_eq!(s["listening"]["bound"], json!([]), "{s}");
    let mv = route_is(rt, &c, RouteKind::RelayDirect);
    catalog(rt, &c, &mv, "through the relay");
    let routes = mv["routes"].as_array().unwrap();
    assert!(
        routes
            .iter()
            .any(|r| r["kind"] == "relay_via_hub" && r["hub_online"] == true),
        "the Mac over the relay is the other route: {mv}"
    );

    // Pairing through the relay (docs 02.08 "Pairing through the relay"):
    // with the Mac listening nowhere the code names only the relay; a
    // tablet pairs through it once the owner allows it on the Mac (a line
    // on `pair`'s stdin, what the sheet's Allow button sends), and gets the
    // relay in the claim result.
    let (text, mut p, mut out) = w.pairing_followed();
    let code = yahui_protocol::pairing::PairingPayload::decode(&text).unwrap();
    assert!(code.addresses.is_empty(), "{code:?}");
    assert_eq!(code.relay_url, relay.url());
    let tablet = {
        let text = text.clone();
        rt.spawn(async move { yahui_client::pair(&text, "Tablet", "iPad", &opts()).await })
    };
    let mut events = Vec::new();
    loop {
        let mut line = String::new();
        assert!(
            out.read_line(&mut line).unwrap() > 0,
            "pair ended: {events:?}"
        );
        let v: Value = serde_json::from_str(&line).unwrap();
        events.push(v.clone());
        if v["event"] == "approval" {
            assert_eq!(v["device"]["name"], "Tablet", "{v}");
            assert_eq!(v["device"]["kind"], "iPad", "{v}");
            assert_eq!(v["via"], "relay", "{v}");
            p.stdin.as_mut().unwrap().write_all(b"allow\n").unwrap();
        }
        if v["event"] == "paired" {
            assert_eq!(v["device"]["name"], "Tablet", "{v}");
            break;
        }
    }
    assert!(
        events
            .iter()
            .any(|v| v["event"] == "relay" && v["state"] == "used"),
        "{events:?}"
    );
    let _ = p.wait();
    let tab = rt.block_on(tablet).unwrap().unwrap();
    let r2 = tab.relay.clone().expect("the relay, after pairing");
    assert_eq!(r2.relay_id, rid);
    // A code without a relay whose addresses do not answer still fails
    // with the phone's words.
    let unreachable = yahui_protocol::pairing::PairingPayload {
        gateway_id: inv.gateway_id.clone(),
        hub_name: "Mac".into(),
        cert_sha256: inv.cert_sha256.clone(),
        addresses: vec!["127.0.0.1:1".into()],
        code: "CODE".into(),
        expires_at_unix: u64::MAX / 2,
        relay_url: String::new(),
        relay_ticket: String::new(),
    };
    let e = rt
        .block_on(yahui_client::pair(
            &unreachable.encode(),
            "Tablet",
            "iPad",
            &opts(),
        ))
        .unwrap_err();
    assert!(e.to_string().contains(yahui_client::NOT_DIRECT), "{e}");

    // The Mac's hub stops: the machine stays, through the relay.
    assert_eq!(w.last(&["hub-ctl", "stop"])["was_running"], true);
    let mv = route_is(rt, &c, RouteKind::RelayDirect);
    catalog(rt, &c, &mv, "through the relay without the Mac");
    // A fresh client with the saved credentials only.
    let c2 = client(c.hub_invites());
    route_is(rt, &c2, RouteKind::RelayDirect);
    c2.shutdown();

    // The relay forwarded TLS records only (what the in-process one saw).
    if let Relay::Test(r) = relay {
        let seen = r.seen();
        only_ciphertext(
            &seen.frames,
            &[
                "session.hello",
                "machines.watch",
                "catalog",
                inv.device_id.as_str(),
                "Phone",
            ],
        );
    }

    // Direct again: the Mac's hub back, devices allowed, the machine too.
    assert_eq!(w.last(&["hub-ctl", "start"])["event"], "ready");
    let s = w.last(&["hub-ctl", "listen", "--on", "--port", "0"]);
    assert_eq!(s["listening"]["enabled"], true, "{s}");
    assert_eq!(
        w.last(&["machines", "direct", "--id", &id, "--set", "on"])["event"],
        "done"
    );
    let mv = route_is(rt, &c, RouteKind::Direct);
    catalog(rt, &c, &mv, "directly again");

    // "Reachable through relay" off for the machine: its listener leaves.
    assert_eq!(
        w.last(&["machines", "relay", "--id", &id, "--set", "off"])["event"],
        "done"
    );
    wait("the machine off the relay", || {
        w.machine()["direct"]["relay_id"].is_null().then_some(())
    });
    c.shutdown();
}

#[test]
fn rotation_moves_everyone_and_retires_the_old_credential_and_a_relay_restart_is_survived() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _ctx = rt.enter();
    let (w, relay, id) = setup(&rt);
    let inv = w.pair(&rt, "Phone");
    let old = inv.clone();
    // Only the relay reaches anything.
    assert_eq!(
        w.last(&["machines", "direct", "--id", &id, "--set", "off"])["event"],
        "done"
    );
    w.last(&["hub-ctl", "listen", "--off"]);
    let c = client(vec![inv]);
    let mv = route_is(&rt, &c, RouteKind::RelayDirect);
    catalog(&rt, &c, &mv, "through the relay");

    // Rotation: a new credential beside the old one...
    let r = w.last(&["relay", "rotate"]);
    assert_eq!(r["rotating"], true, "{r}");
    let file = r["secrets_file"].as_str().unwrap().to_owned();
    let secrets: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    let hashes: Vec<String> = secrets["RELAY_TOKEN_SHA256"]
        .as_str()
        .unwrap()
        .split(',')
        .map(str::to_owned)
        .collect();
    assert_eq!(hashes.len(), 2, "{secrets}");
    // ...not finished before the relay takes it,
    assert_eq!(
        w.last(&["relay", "rotate", "--finish"])["code"],
        "not_accepted"
    );
    relay.set_hashes(hashes.clone());
    let r = w.last(&["relay", "rotate", "--finish"]);
    assert_eq!(r["rotating"], false, "{r}");
    let new_hash = r["credential_sha256"].as_str().unwrap().to_owned();
    assert_eq!(new_hash, hashes[0]);
    // The secrets file now names only the new hash (deploying it retires the old).
    let after: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(after["RELAY_TOKEN_SHA256"], json!(new_hash));
    // The device learns the new credential over its connection.
    rt.block_on(c.wait_for(TIMEOUT, |c| {
        c.hub_invites()
            .iter()
            .all(|i| {
                i.relay
                    .as_ref()
                    .is_some_and(|r| yahui_relay::token_sha256(&r.token) == new_hash)
            })
            .then_some(())
    }))
    .expect("every hub's relay credential rotated on the device");
    // The machine got it too (its listener reconnects with it).
    wait("the machine with the new credential", || {
        let st = w.last(&["devices", "list"]);
        (st["machines"][&id]["relay_state"] == "connected").then_some(())
    });
    // The owner retires the old hash; existing connections are cut (as a
    // Worker redeploy does) and everyone comes back with the new one.
    relay.set_hashes(vec![new_hash.clone()]);
    relay.stop();
    let addr = relay.addr;
    drop(relay);
    // (The aborted accept task lets go of the port a moment later.)
    let relay = wait("the relay restarted on its port", || {
        rt.block_on(TestRelay::start(addr, vec![new_hash.clone()]))
            .ok()
    });
    wait("the Mac's hub back on the relay", || {
        (w.relay_state()["state"] == "connected").then_some(())
    });
    let mv = route_is(&rt, &c, RouteKind::RelayDirect);
    catalog(&rt, &c, &mv, "after the relay restarted");

    // A device that kept the old credential is refused by the relay.
    let e = rt
        .block_on(Connection::connect(
            &Invite {
                addresses: vec![],
                ..old.clone()
            },
            &opts(),
        ))
        .err()
        .expect("refused");
    assert!(
        matches!(
            e,
            ConnectError::Relay(yahui_relay::RelayError::Unauthorized)
        ),
        "{e:?}"
    );
    // No credential at all: refused before reaching any machine.
    let mut none = old.clone();
    none.addresses.clear();
    if let Some(r) = none.relay.as_mut() {
        r.token = String::new();
    }
    assert!(matches!(
        rt.block_on(Connection::connect(&none, &opts())).err(),
        Some(ConnectError::Relay(yahui_relay::RelayError::Unauthorized))
    ));
    assert!(relay.seen().refused >= 2);

    // Removing the relay: the Mac's listener leaves; the machine follows.
    let r = w.last(&["relay", "remove"]);
    assert_eq!(r["configured"], false, "{r}");
    assert!(
        r["delete_command"]
            .as_str()
            .unwrap()
            .ends_with("&& ./node_modules/.bin/cf workers delete yahui-relay"),
        "{r}"
    );
    assert!(
        !std::path::Path::new(&file).exists(),
        "no secrets file without a relay"
    );
    assert_eq!(w.relay_state()["state"], "off");
    wait("the machine off the relay", || {
        w.machine()["direct"]["relay_id"].is_null().then_some(())
    });
    c.shutdown();
}

/// `relay serve` started from the Mac's kit (the "server" is this computer):
/// the kit's gateway with the kit's credentials file. Returns the process
/// and its address.
fn serve_kit(kit: &Path) -> (std::process::Child, String) {
    serve_kit_with(kit, &[])
}

fn serve_kit_with(kit: &Path, extra: &[&str]) -> (std::process::Child, String) {
    let mut p = Command::new(kit.join("yahui-gateway"))
        .args([
            "relay",
            "serve",
            "--listen",
            "127.0.0.1:0",
            "--credentials-file",
        ])
        .arg(kit.join("config/credentials"))
        .args(["--reload-interval-ms", "100"])
        .args(extra)
        .env("YAHUI_LOG", "debug")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(p.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let v: Value = serde_json::from_str(&line).unwrap_or_else(|_| panic!("{line:?}"));
    (p, v["addr"].as_str().unwrap().to_owned())
}

struct Kill(std::process::Child);
impl Drop for Kill {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The Mac's flow for a self-hosted relay (02.08 "Self-hosted relay"): the
/// kit (gateway for the server's architecture, compose files, only the
/// credential's hash), the commands, `relay serve` from that kit, setup and
/// check, rotation through the credentials file without a restart, and
/// removal that only forgets it on the Mac.
#[test]
fn a_self_hosted_relay_from_the_kit_rotates_and_is_removed() {
    let w = World::new();
    assert_eq!(w.last(&["hub-ctl", "start"])["event"], "ready");
    let mut outputs = Vec::new();
    let pre = w.last(&[
        "relay",
        "prepare",
        "--kind",
        "selfhost",
        "--url",
        "https://relay.example.com",
        "--ssh",
        "me@relay.example.com",
        "--arch",
        "aarch64",
    ]);
    outputs.push(pre.clone());
    assert_eq!(
        (pre["kind"].as_str(), pre["pending"].as_bool()),
        (Some("selfhost"), Some(true)),
        "{pre}"
    );
    let kit = PathBuf::from(pre["kit_dir"].as_str().unwrap());
    assert_eq!(kit, w.home().join("relay/selfhost"));
    for f in [
        "Dockerfile",
        "docker-compose.yml",
        "Caddyfile",
        "relay.env.example",
        "README.md",
        "yahui-relay.service",
    ] {
        assert!(kit.join(f).is_file(), "{f}");
    }
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&kit.join("start.sh")), 0o755);
    assert_eq!(mode(&kit), 0o700);
    // The gateway for the server's architecture, from the app's gateways.
    assert_eq!(
        std::fs::read(kit.join("yahui-gateway")).unwrap(),
        std::fs::read(w.root().join("payloads/yahui-gateway-linux-aarch64")).unwrap()
    );
    assert_eq!(mode(&kit.join("yahui-gateway")), 0o755);
    let env = std::fs::read_to_string(kit.join("relay.env")).unwrap();
    assert!(env.contains("\nRELAY_DOMAIN=relay.example.com\n"), "{env}");
    // The guide, next to the files it names.
    assert!(std::fs::read_to_string(kit.join("relay-setup.md"))
        .unwrap()
        .contains("## 3. Own server (operator)"));
    assert_eq!(pre["guide"], json!(kit.join("relay-setup.md")));
    // The users file: this Mac's own entry, only the hash of the
    // credential the Mac made.
    let creds = kit.join("config/credentials");
    assert_eq!(mode(&creds), 0o600);
    let users = |p: &Path| {
        yahui_relay::serve::UsersFile::parse(&std::fs::read_to_string(p).unwrap())
            .unwrap()
            .users
    };
    let hex = |u: &yahui_relay::serve::User| -> Vec<String> {
        u.hashes.iter().map(yahui_relay::serve::hex).collect()
    };
    let us = users(&creds);
    assert_eq!(us.len(), 1, "{us:?}");
    let label = pre["label"].as_str().unwrap().to_owned();
    assert_eq!(us[0].label, label);
    assert!(us[0].enabled);
    let hash = hex(&us[0])[0].clone();
    assert_eq!(hex(&us[0]), vec![hash.clone()]);
    let next: Value =
        serde_json::from_slice(&std::fs::read(w.home().join("hub/relay-next.json")).unwrap())
            .unwrap();
    let token = next["token"].as_str().unwrap().to_owned();
    assert_eq!(yahui_relay::token_sha256(&token), hash);
    assert!(
        !w.home().join("hub/relay-secrets.json").exists(),
        "no Worker secrets file"
    );
    // The commands, with the names filled in.
    let k = kit.display().to_string();
    assert_eq!(
        pre["copy_command"],
        format!("scp -rp '{k}' me@relay.example.com:yahui-relay")
    );
    assert_eq!(
        pre["start_command"],
        "ssh -t me@relay.example.com 'cd yahui-relay && ./start.sh'"
    );
    // Only this Mac's entry, with the server's own gateway.
    assert_eq!(
        pre["credentials_command"],
        format!("ssh me@relay.example.com 'yahui-relay/yahui-gateway relay users --file yahui-relay/config/credentials put --label \"{label}\" --hash {hash}'")
    );
    assert_eq!(pre["secret_command"], pre["credentials_command"]);
    assert!(pre["deploy_command"].is_null() && pre["upgrade_command"].is_string());
    // Another user of the same server (added by the operator) stays
    // through everything this Mac writes.
    let other = yahui_relay::token_sha256(&yahui_relay::new_token());
    let st = Command::new(gateway())
        .args(["relay", "users", "--file"])
        .arg(&creds)
        .args(["add", "--label", "Someone else", "--hash", &other])
        .output()
        .unwrap();
    assert!(st.status.success(), "{st:?}");

    // The owner starts it on the server (here: the kit itself).
    let (server, addr) = serve_kit(&kit);
    let _server = Kill(server);
    let url = format!("http://{addr}");
    let r = w.last(&["relay", "setup", "--url", &url]);
    outputs.push(r.clone());
    assert_eq!(
        (r["kind"].as_str(), r["configured"].as_bool()),
        (Some("selfhost"), Some(true)),
        "{r}"
    );
    assert_eq!(r["credential_sha256"], json!(hash));
    let c = w.last(&["relay", "check"]);
    outputs.push(c.clone());
    assert_eq!(c["kind"], "selfhost", "{c}");
    assert_eq!(c["credential_accepted"], true, "{c}");
    assert_eq!(c["protocol"], 1, "{c}");
    assert_eq!(c["compatible"], true, "{c}");
    assert!(
        c["version"].as_str().unwrap().starts_with("0."),
        "the gateway's version: {c}"
    );
    // The same binary serves the relay: the same build as the checking gateway (no upgrade due).
    assert_eq!(c["version"], c["gateway_version"], "{c}");
    wait("the Mac's hub on the self-hosted relay", || {
        (w.relay_state()["state"] == "connected").then_some(())
    });
    let old = token;

    // Rotation: both hashes in the file (the shown command writes the
    // server's; here the server reads the kit's), no restart.
    let r = w.last(&["relay", "rotate"]);
    outputs.push(r.clone());
    assert_eq!(r["rotating"], true, "{r}");
    let us = users(&creds);
    assert_eq!(us.len(), 2, "{us:?}");
    let lines = hex(&us[0]);
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[1], hash, "new first, then old");
    assert_eq!(hex(&us[1]), vec![other.clone()], "the other user stays");
    assert_eq!(
        r["credentials_command"],
        format!("ssh me@relay.example.com 'yahui-relay/yahui-gateway relay users --file yahui-relay/config/credentials put --label \"{label}\" --hash {} --hash {}'", lines[0], lines[1])
    );
    let r = wait("the new credential accepted", || {
        let r = w.last(&["relay", "rotate", "--finish"]);
        (r["event"] == "relay").then_some(r)
    });
    outputs.push(r.clone());
    assert_eq!(r["rotating"], false, "{r}");
    assert_eq!(r["credential_sha256"], json!(lines[0]));
    let us = users(&creds);
    assert_eq!(hex(&us[0]), vec![lines[0].clone()], "the new hash only");
    assert_eq!(hex(&us[1]), vec![other.clone()], "the other user stays");
    let old_cfg = yahui_relay::RelayConfig {
        url: url.clone(),
        token: old.clone(),
    };
    let rt = tokio::runtime::Runtime::new().unwrap();
    wait("the old credential retired", || {
        (!rt.block_on(yahui_relay::check(&old_cfg))
            .unwrap()
            .credential_accepted)
            .then_some(())
    });
    wait("the Mac's hub on the relay with the new credential", || {
        (w.relay_state()["state"] == "connected").then_some(())
    });
    let s = w.last(&["relay", "show"]);
    outputs.push(s.clone());
    assert_eq!(
        (s["kind"].as_str(), s["state"].as_str()),
        (Some("selfhost"), Some("connected")),
        "{s}"
    );

    // Nothing about quotas or Cloudflare, and never the credential.
    let all = serde_json::to_string(&outputs).unwrap();
    for word in ["quota", "workers.dev", "cf deploy", old.as_str()] {
        assert!(!all.contains(word), "{word:?} in {all}");
    }

    // Remove: forgotten on the Mac only; the server is the owner's to stop.
    let r = w.last(&["relay", "remove"]);
    assert_eq!(
        (r["kind"].as_str(), r["configured"].as_bool()),
        (Some("selfhost"), Some(false)),
        "{r}"
    );
    assert_eq!(
        r["stop_command"],
        "ssh -t me@relay.example.com 'cd yahui-relay && docker compose down'"
    );
    assert!(r["reminder"]
        .as_str()
        .unwrap()
        .contains("until you stop it"));
    assert!(!kit.exists() && !w.home().join("hub/relay-kind.json").exists());
    assert_eq!(w.relay_state()["state"], "off");
    let s = w.last(&["relay", "show"]);
    assert_eq!(
        (s["kind"].as_str(), s["configured"].as_bool()),
        (Some("cloudflare"), Some(false)),
        "{s}"
    );
}

/// `relay users …` on the operator's users file (the kit's here).
fn users_cmd(file: &Path, args: &[&str]) -> Value {
    let out = Command::new(gateway())
        .args(["relay", "users", "--json", "--file"])
        .arg(file)
        .args(args)
        .output()
        .unwrap();
    serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|_| panic!("{args:?}: {}", String::from_utf8_lossy(&out.stderr)))
}

/// This Mac's credential as its hub keeps it (tests only read it).
fn stored_token(w: &World) -> String {
    let v: Value =
        serde_json::from_slice(&std::fs::read(w.home().join("hub/relay.json")).unwrap()).unwrap();
    v["token"].as_str().unwrap().to_owned()
}

/// Two Macs on one self-hosted relay (02.08 "Several users"): the operator
/// runs it from its kit; the member joins (only its hash goes to the
/// operator), is "not accepted yet" with the operator's message until the
/// operator adds it, then is set up by its own check. Neither reaches the
/// other's listener; the operator sees live counts; disabling the member
/// cuts it at once; the member's removal reminds it to ask the operator.
/// The prompts for both name the guide and never carry a credential or hash.
#[test]
fn a_member_joins_an_operators_relay_and_users_stay_apart() {
    let op = World::new();
    let mem = World::new();
    assert_eq!(op.last(&["hub-ctl", "start"])["event"], "ready");
    assert_eq!(mem.last(&["hub-ctl", "start"])["event"], "ready");
    // The operator's prompt: prepares the kit; the hash only as a file.
    let p = op.last(&[
        "relay",
        "prompt",
        "--kind",
        "selfhost",
        "--domain",
        "relay.example.com",
        "--ssh",
        "me@relay.example.com",
    ]);
    assert_eq!(p["event"], "relay_prompt", "{p}");
    let text = p["prompt"].as_str().unwrap();
    let kit = PathBuf::from(p["relay"]["kit_dir"].as_str().unwrap());
    let creds = kit.join("config/credentials");
    let op_hash = yahui_relay::serve::hex(
        &yahui_relay::serve::UsersFile::parse(&std::fs::read_to_string(&creds).unwrap())
            .unwrap()
            .users[0]
            .hashes[0],
    );
    assert!(text.contains("\"3. Own server (operator)\""), "{text}");
    // The guide only by its GitHub link and anchor (the copy in the kit is not named).
    let url = "https://github.com/zhengbuqian/yahui/blob/master/docs/guides/relay-setup.md#3-own-server-operator";
    assert!(text.contains(url), "{text}");
    assert_eq!(p["guide_url"], url);
    assert!(!text.contains("relay-setup.md (") && !text.contains(&format!("{}", kit.join("relay-setup.md").display())), "{text}");
    assert!(kit.join("relay-setup.md").is_file(), "the kit still carries the guide");
    assert!(
        text.contains("https://relay.example.com") && text.contains("ssh me@relay.example.com")
    );
    assert!(
        text.contains(&creds.display().to_string()),
        "names the hash file"
    );
    assert!(!text.contains(&op_hash), "never the hash itself");
    let next: Value =
        serde_json::from_slice(&std::fs::read(op.home().join("hub/relay-next.json")).unwrap())
            .unwrap();
    assert!(!text.contains(next["token"].as_str().unwrap()));
    assert!(text.lines().count() <= 25, "{text}");

    // The operator's relay, from the kit, with a refusal message.
    let (server, addr) = serve_kit_with(
        &kit,
        &["--refusal-message", "Ask the operator at ops@example.com."],
    );
    let _server = Kill(server);
    let url = format!("http://{addr}");
    assert_eq!(
        op.last(&["relay", "setup", "--url", &url])["configured"],
        true
    );
    assert_eq!(op.last(&["relay", "check"])["credential_accepted"], true);
    wait("the operator's hub on the relay", || {
        (op.relay_state()["state"] == "connected").then_some(())
    });

    // The member joins: only its hash, and the text for the operator.
    let j = mem.last(&["relay", "join", "--url", &url]);
    assert_eq!(
        (j["role"].as_str(), j["pending"].as_bool()),
        (Some("member"), Some(true)),
        "{j}"
    );
    let mem_hash = j["hashes"][0].as_str().unwrap().to_owned();
    let to_op = j["send_to_operator"].as_str().unwrap();
    assert!(to_op.contains(&mem_hash) && to_op.contains(&url), "{to_op}");
    let mem_next: Value =
        serde_json::from_slice(&std::fs::read(mem.home().join("hub/relay-next.json")).unwrap())
            .unwrap();
    let mem_token = mem_next["token"].as_str().unwrap().to_owned();
    assert_eq!(yahui_relay::token_sha256(&mem_token), mem_hash);
    assert!(!j.to_string().contains(&mem_token), "never the credential");
    assert!(
        j["kit_dir"].is_null() && j["credentials_command"].is_null(),
        "no server commands"
    );
    let mp = mem.last(&[
        "relay", "prompt", "--kind", "selfhost", "--role", "member", "--url", &url,
    ]);
    let mt = mp["prompt"].as_str().unwrap();
    assert!(
        mt.contains("\"4. Join someone else's relay (member)\""),
        "{mt}"
    );
    assert!(!mt.contains(&mem_hash) && !mt.contains(&mem_token), "{mt}");
    // Not accepted yet, with the operator's words.
    let c = mem.last(&["relay", "check"]);
    assert_eq!(
        (
            c["credential_accepted"].as_bool(),
            c["status"].as_str(),
            c["role"].as_str()
        ),
        (Some(false), Some("not_accepted_yet"), Some("member")),
        "{c}"
    );
    assert_eq!(c["refusal_message"], "Ask the operator at ops@example.com.");
    assert_eq!(mem.last(&["relay", "show"])["configured"], false);

    // The operator adds the member (both Macs share a label here: the
    // same computer name; hashes tell them apart).
    let label = j["label"].as_str().unwrap();
    let r = users_cmd(&creds, &["put", "--label", label, "--hash", &mem_hash]);
    assert_eq!(r["event"], "users", "{r}");
    let c = wait("the member accepted", || {
        let c = mem.last(&["relay", "check"]);
        (c["credential_accepted"] == true).then_some(c)
    });
    assert_eq!(c["set_up"], true, "{c}");
    let s = mem.last(&["relay", "show"]);
    assert_eq!(
        (s["configured"].as_bool(), s["pending"].as_bool()),
        (Some(true), Some(false)),
        "{s}"
    );
    wait("the member's hub on the relay", || {
        (mem.relay_state()["state"] == "connected").then_some(())
    });
    // Later prompts follow the relay this Mac has (kind and role stored).
    let rp = mem.last(&[
        "relay",
        "prompt",
        "--kind",
        "cloudflare",
        "--task",
        "rotate",
    ]);
    assert_eq!(
        (
            rp["kind"].as_str(),
            rp["role"].as_str(),
            rp["section"].as_str()
        ),
        (
            Some("selfhost"),
            Some("member"),
            Some("5. Rotate the credential")
        ),
        "{rp}"
    );

    // Apart: neither credential reaches the other's listener, and the
    // answer is that of an id nobody listens on.
    let rt = tokio::runtime::Runtime::new().unwrap();
    let op_id = op.last(&["relay", "show"])["relay_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let mem_id = s["relay_id"].as_str().unwrap().to_owned();
    let cfg = |t: String| yahui_relay::RelayConfig {
        url: url.clone(),
        token: t,
    };
    let dial = |t: String, id: &str| {
        rt.block_on(yahui_relay::dial(
            &cfg(t),
            id,
            yahui_relay::Batching::default(),
        ))
        .err()
    };
    assert_eq!(
        dial(stored_token(&mem), &op_id),
        Some(yahui_relay::RelayError::NotListening)
    );
    assert_eq!(
        dial(stored_token(&op), &mem_id),
        Some(yahui_relay::RelayError::NotListening)
    );
    // The operator's list: both entries, live counts, labels local only.
    let ambiguous = users_cmd(&creds, &["disable", label]);
    assert_eq!(
        ambiguous["event"], "error",
        "two users with this label: {ambiguous}"
    );
    let l = wait("live counts", || {
        let l = users_cmd(&creds, &["list", "--server", &addr]);
        let ok = l["users"]
            .as_array()
            .is_some_and(|u| u.len() == 2 && u.iter().all(|x| x["listeners"] == 1));
        ok.then_some(l)
    });
    assert!(!l.to_string().contains(&mem_token));

    // Disabled: the member's listener is closed at once and refused.
    let d = users_cmd(&creds, &["disable", &mem_hash[..10]]);
    assert_eq!(d["event"], "users", "{d}");
    wait("the member cut off", || {
        (mem.relay_state()["state"] == "unauthorized").then_some(())
    });
    assert_eq!(op.relay_state()["state"], "connected", "the operator stays");
    let c = mem.last(&["relay", "check"]);
    assert_eq!(c["credential_accepted"], false, "{c}");

    // The member leaves: forgotten here, the operator is to remove it.
    let r = mem.last(&["relay", "remove"]);
    assert_eq!(
        (r["role"].as_str(), r["configured"].as_bool()),
        (Some("member"), Some(false)),
        "{r}"
    );
    assert!(
        r["reminder"].as_str().unwrap().contains(&mem_hash[..8]),
        "{r}"
    );
    assert!(!mem.home().join("hub/relay-kind.json").exists());
    let x = users_cmd(&creds, &["remove", &mem_hash[..10]]);
    assert_eq!(x["event"], "users", "{x}");
    assert_eq!(
        users_cmd(&creds, &["list"])["users"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

/// A machine hub's folder (`~/.yahui` of a machine a Mac manages) takes no
/// relay of its own: one there reaches no device. Setting one up there is
/// refused and writes nothing; one an earlier gateway wrote is shown as not
/// in use and is removed without a Worker or server command. `relay show`
/// says in `in_use` and one `summary` line whether a relay is configured
/// and in use: none, a set-up not finished, refused by the relay, in use,
/// the hub stopped.
#[test]
fn a_machine_hubs_folder_takes_no_relay_and_show_says_whether_one_is_in_use() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _ctx = rt.enter();
    let relay = rt
        .block_on(TestRelay::start("127.0.0.1:0".parse().unwrap(), vec![]))
        .unwrap();
    let url = relay.url();
    let w = World::new();
    let said = |v: &Value| {
        let summary = v["summary"].as_str().unwrap_or_else(|| panic!("{v}"));
        (v["configured"].clone(), v["in_use"].clone(), summary.to_owned())
    };
    let s = w.last(&["relay", "show"]);
    assert_eq!(
        said(&s),
        (json!(false), json!(false), "No relay is configured.".into()),
        "{s}"
    );

    // The machine's folder becomes its hub's: the Mac's registry copy is there.
    assert_eq!(w.last(&["hub-ctl", "start"])["event"], "ready");
    let done = w.last(&["machines", "add", "--target", "me@box"]);
    assert_eq!(done["event"], "done", "{done}");
    let md = w.remote_dir();
    // A replica is written as a hidden temporary file and then renamed: the
    // folder is a machine hub's once a finished `*.json` copy is there.
    wait("the Mac's registry on the machine", || {
        std::fs::read_dir(md.join("hub/replicas"))
            .ok()?
            .flatten()
            .find(|e| e.path().extension().is_some_and(|x| x == "json"))
            .map(|_| ())
    });
    let in_machine = |args: &[&str]| -> (bool, Value) {
        let mut c = Command::new(gateway());
        w.env(&mut c);
        let out = c
            .args(args)
            .arg("--home")
            .arg(&md)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        let last = String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .last()
            .unwrap_or(Value::Null);
        (out.status.success(), last)
    };
    for args in [
        vec!["relay", "setup", "--url", url.as_str()],
        vec!["relay", "join", "--url", "https://relay.example.com"],
        vec!["relay", "prepare"],
        vec!["relay", "prepare", "--kind", "selfhost"],
        vec!["relay", "prompt", "--kind", "cloudflare"],
    ] {
        let (ok, v) = in_machine(&args);
        assert!(!ok, "{args:?} succeeded in a machine hub's folder: {v}");
        assert_eq!(v["code"], "machine_hub", "{args:?}: {v}");
        assert!(
            v["remedy"].as_str().unwrap().contains("Yahui app's folder"),
            "{v}"
        );
    }
    let (ok, v) = in_machine(&["relay", "show"]);
    assert!(ok, "{v}");
    assert_eq!((&v["configured"], &v["in_use"]), (&json!(false), &json!(false)), "{v}");
    assert!(
        v["summary"].as_str().unwrap().contains("machine hub's folder"),
        "{v}"
    );
    for f in [
        "hub/relay.json",
        "hub/relay-kind.json",
        "hub/relay-next.json",
        "hub/relay-secrets.json",
        "relay",
    ] {
        assert!(!md.join(f).exists(), "{f} written in the machine hub's folder");
    }
    // A relay an earlier gateway set up there: configured, not in use, and
    // removed from the folder only.
    let stray = json!({"url": "https://relay.example.com", "token": "t".repeat(43),
                       "relay_id": "2".repeat(32), "enabled": true});
    std::fs::write(md.join("hub/relay.json"), stray.to_string()).unwrap();
    let (_, v) = in_machine(&["relay", "show"]);
    assert_eq!((&v["configured"], &v["in_use"]), (&json!(true), &json!(false)), "{v}");
    assert!(v["summary"].as_str().unwrap().contains("not in use"), "{v}");
    let (ok, v) = in_machine(&["relay", "remove"]);
    assert!(ok, "{v}");
    assert_eq!(v["configured"], false, "{v}");
    assert!(
        v.get("delete_command").is_none() && v.get("stop_command").is_none(),
        "{v}"
    );
    assert!(!md.join("hub/relay.json").exists());
    assert!(!md.join("relay").exists(), "nothing of the Worker written there");

    // The app's folder: a set-up started, not finished.
    let pre = w.last(&["relay", "prepare"]);
    assert_eq!(pre["pending"], true, "{pre}");
    let (configured, in_use, summary) = said(&pre);
    assert_eq!((configured, in_use), (json!(false), json!(false)), "{pre}");
    assert!(
        summary.starts_with("No relay is configured yet: a set-up was started"),
        "{pre}"
    );
    // Set up, but the relay does not take the credential yet.
    let r = w.last(&["relay", "setup", "--url", &url]);
    assert_eq!(r["configured"], true, "{r}");
    wait("the listener refused", || {
        (w.relay_state()["state"] == "unauthorized").then_some(())
    });
    let s = w.last(&["relay", "show"]);
    assert_eq!(
        said(&s),
        (
            json!(true),
            json!(false),
            format!("The relay at {url} is configured but not in use: it does not accept this Mac's credential.")
        ),
        "{s}"
    );
    // The relay takes it: in use.
    let secrets: Value =
        serde_json::from_slice(&std::fs::read(pre["secrets_file"].as_str().unwrap()).unwrap())
            .unwrap();
    relay.set_hashes(vec![secrets["RELAY_TOKEN_SHA256"]
        .as_str()
        .unwrap()
        .to_owned()]);
    let c = w.last(&["relay", "check"]);
    assert_eq!(c["credential_accepted"], true, "{c}");
    let s = wait("the relay in use", || {
        let s = w.last(&["relay", "show"]);
        (s["in_use"] == true).then_some(s)
    });
    assert_eq!(
        said(&s),
        (
            json!(true),
            json!(true),
            format!("The relay at {url} is configured and in use.")
        )
    );
    // The hub stopped: configured, not in use.
    assert_eq!(w.last(&["hub-ctl", "stop"])["was_running"], true);
    let s = w.last(&["relay", "show"]);
    assert_eq!(
        said(&s),
        (
            json!(true),
            json!(false),
            format!("The relay at {url} is configured; not in use while the hub is not running.")
        ),
        "{s}"
    );
}
