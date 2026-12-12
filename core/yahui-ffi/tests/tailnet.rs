//! The device's own Tailscale node end to end (docs/02-gateway/02.09,
//! "Tests"): this process's node (the Go wrapper's archive built for this
//! computer), the test network (`yahui-testnet`: Tailscale's test control
//! server with a relay and STUN on loopback, and a helper node that
//! forwards its tailnet port 7443 to a local port), a real hub on loopback
//! behind the helper with a fake-backend machine (the hub tests' harness)
//! that offers devices only the helper's name (`--advertise-only`), and the
//! FFI driven as Swift drives it.
//!
//! Opt-in: built only with the `tailnet` feature, and skipped unless
//! `YAHUI_TESTNET_BIN` names the test network's program. The hub harness
//! needs `yahui-gateway` in the same target directory:
//!
//! ```text
//! cd core && cargo build -p yahui-gateway
//! YAHUI_TAILNET_LIB_DIR=<dir of libyahui_tailnet.a for this Mac> \
//! YAHUI_TESTNET_BIN=<path of yahui-testnet> \
//!   cargo test -p yahui-ffi --features tailnet --test tailnet
//! ```
//!
//! Nothing here dials a tailnet address through this computer's own
//! routes: a computer running Tailscale routes 100.64.0.0/10 into its real
//! tailnet. The pairing code and the hub name the helper only by its
//! MagicDNS name (`machine-a.example.ts.net:7443`), which the system's DNS
//! does not resolve: the system's attempt ends at the lookup and only the
//! node's attempt reaches the helper. Dialling by IP address through the
//! node is covered by the wrapper's Go tests.
//!
//! - A pairing code that names only the helper cannot be used while the
//!   node is off; with the node running it pairs and connects through the
//!   node: the hub's route is `tailnet`, the machine `direct`; stopping
//!   the node ends the link, and the hub cannot be reached again.
//! - With sign-in required the node waits in `needs_login` with a URL;
//!   opening the URL brings it to `running`; signing out returns it to
//!   `needs_login`.

#[path = "../../yahui-hub/tests/common/mod.rs"]
mod common;

use common::World;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use yahui_client::tailnet::is_tailnet_address;
use yahui_ffi::*;

const TIMEOUT: Duration = Duration::from_secs(90);

/// The name the test network gives its helper (`yahui-testnet`'s default port).
const HELPER_NAME: &str = "machine-a.example.ts.net:7443";

/// One node per process: the scenarios take turns.
static NODE: Mutex<()> = Mutex::new(());

/// The test network's program; `None`: the test is skipped.
fn testnet_bin() -> Option<PathBuf> {
    let p = std::env::var_os("YAHUI_TESTNET_BIN").map(PathBuf::from);
    if p.is_none() {
        eprintln!("skipped: YAHUI_TESTNET_BIN is not set");
    }
    p
}

fn block<F: std::future::Future>(f: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(f)
}

/// Polls `f` every 100 ms until it returns `Some`.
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

/// The node's status once `f` holds, followed with `tailnet_next_status`.
fn status_until(what: &str, f: impl Fn(&TailnetStatus) -> bool) -> TailnetStatus {
    let deadline = Instant::now() + TIMEOUT;
    let mut s = tailnet_status();
    while !f(&s) {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for the node to be {what}: {s:?}"
        );
        s = block(tailnet_next_status(s.seq));
    }
    s
}

/// The test network, running until dropped (its stdin closes).
struct TestNet {
    child: Child,
    control_url: String,
    /// The helper's MagicDNS name and port; empty when the control server
    /// gave it none.
    name: String,
}

impl TestNet {
    fn start(bin: &Path, dir: &Path, forward: &str, login: bool) -> TestNet {
        std::fs::create_dir_all(dir).unwrap();
        let log = std::fs::File::create(dir.join("testnet.log")).unwrap();
        let mut c = Command::new(bin);
        c.arg("--dir")
            .arg(dir)
            .args(["--forward", forward, "--port", "7443"]);
        if login {
            c.arg("--login");
        }
        let mut child = c
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(log)
            .spawn()
            .unwrap_or_else(|e| panic!("{}: {e}", bin.display()));
        let out = child.stdout.take().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut line = String::new();
            let _ = BufReader::new(out).read_line(&mut line);
            let _ = tx.send(line);
        });
        let line = rx
            .recv_timeout(TIMEOUT)
            .expect("yahui-testnet printed no ready line");
        let v: Value = serde_json::from_str(&line)
            .unwrap_or_else(|e| panic!("yahui-testnet printed {line:?}: {e}"));
        let field = |k: &str| {
            v[k].as_str()
                .unwrap_or_else(|| panic!("no {k} in {v}"))
                .to_owned()
        };
        TestNet {
            control_url: field("control_url"),
            name: field("name"),
            child,
        }
    }
}

impl Drop for TestNet {
    fn drop(&mut self) {
        drop(self.child.stdin.take());
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if let Ok(Some(_)) = self.child.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Starts the node in a fresh directory against `net` and waits for `want`.
fn start_node(dir: &Path, hostname: &str, net: &TestNet, want: &str) -> TailnetStatus {
    assert!(tailnet_available(), "built without the node");
    std::fs::create_dir_all(dir).unwrap();
    block(tailnet_start(
        dir.to_str().unwrap().to_owned(),
        hostname.to_owned(),
        net.control_url.clone(),
    ))
    .unwrap();
    status_until(want, |s| s.state == want)
}

fn stop_node() {
    tailnet_stop();
    status_until("off", |s| s.state == "off");
}

/// An HTTP GET of `url` (`http://host:port/path`); its status line.
fn http_get(url: &str) -> String {
    let rest = url
        .strip_prefix("http://")
        .unwrap_or_else(|| panic!("not an http URL: {url}"));
    let (host, path) = match rest.split_once('/') {
        Some((h, p)) => (h, format!("/{p}")),
        None => (rest, "/".to_owned()),
    };
    let mut s = std::net::TcpStream::connect(host).unwrap();
    s.set_read_timeout(Some(TIMEOUT)).unwrap();
    write!(
        s,
        "GET {path} HTTP/1.0\r\nHost: {host}\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut out = String::new();
    let _ = s.read_to_string(&mut out);
    out.lines().next().unwrap_or_default().to_owned()
}

fn config(connect_timeout_ms: u32) -> ClientConfig {
    ClientConfig {
        connect_timeout_ms,
        ..default_client_config()
    }
}

/// The hub's status once `f` holds.
fn hub_until(c: &YahuiClient, what: &str, f: impl Fn(&HubStatus) -> bool) -> HubStatus {
    wait(what, || c.hubs().into_iter().next().filter(|h| f(h)))
}

#[test]
fn a_code_naming_only_the_helper_pairs_and_connects_through_the_node() {
    let Some(bin) = testnet_bin() else { return };
    let _one = NODE.lock().unwrap_or_else(|e| e.into_inner());
    let rt = tokio::runtime::Runtime::new().unwrap();
    let w = World::new();
    let src = w.source("A").start();
    // The hub starts first, since its port is known only once it listens,
    // and the helper then forwards to it. The helper's name is fixed, so
    // the hub can advertise it before the helper runs.
    let name = HELPER_NAME.to_owned();
    assert!(
        is_tailnet_address(&name),
        "the helper has no MagicDNS name: {name:?}"
    );
    // Before anything is dialled: if the system's DNS knew the name, the
    // system's attempt would leave this computer.
    assert!(
        std::net::ToSocketAddrs::to_socket_addrs(name.as_str()).is_err(),
        "{name} resolves in the system's DNS"
    );
    let sock = w.root().join("hub-run/hub.sock");
    let hub = w
        .hub("HA", &src, &[])
        .arg("--listen-unix")
        .arg(sock.to_str().unwrap())
        .arg("--advertise")
        .arg(&name)
        .arg("--advertise-only")
        .start();
    let net = TestNet::start(&bin, &w.root().join("testnet"), &hub.addr(), false);
    assert_eq!(net.name, name, "the helper's name");
    let gateway_id = hub.info()["gateway_id"].as_str().unwrap().to_owned();

    // A pairing code that names only the helper, opened on the local
    // socket. That connection stays open: its codes end with it.
    let local = rt.block_on(async {
        let inv = yahui_client::Invite::local(&gateway_id, &sock);
        loop {
            match yahui_client::Connection::connect(&inv, &Default::default()).await {
                Ok((c, _)) => break c,
                Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
            }
        }
    });
    let text = rt
        .block_on(local.request("pairing.start", json!({"permission": "control"})))
        .unwrap()["payload"]
        .as_str()
        .unwrap()
        .to_owned();
    // The hub offers only what it advertises, not its loopback listener.
    let p = yahui_protocol::pairing::PairingPayload::decode(&text).unwrap();
    assert_eq!(p.addresses, [name.clone()]);

    // The node off: the name is dialled through the system only, which
    // fails at the lookup, before the attempt's timeout.
    assert_eq!(tailnet_status().state, "off");
    let e = block(pair_device(
        text.clone(),
        "Test Phone".into(),
        "iPhone".into(),
        config(3000),
    ))
    .unwrap_err();
    match &e {
        PairingError::Unreachable { message } => {
            assert!(!message.contains("timed out"), "{message}")
        }
        e => panic!("{e:?}"),
    }

    // The node running: the same code pairs through it (the system's
    // attempt fails at the lookup; the node's starts then, or 250 ms on).
    let me = start_node(&w.root().join("node"), "yahui-test-phone", &net, "running");
    assert!(
        !me.tailnet.is_empty() && !me.name.is_empty() && !me.addresses.is_empty(),
        "{me:?}"
    );
    let invite = block(pair_device(
        text,
        "Test Phone".into(),
        "iPhone".into(),
        config(5000),
    ))
    .unwrap();
    // The claim result too names only the helper.
    assert_eq!(invite.addresses, [name.clone()]);
    drop(local);

    // Connected through the node, the name resolved by the node. The
    // client keeps only the name, so nothing else could be the route.
    let only = |a: &str| Invite {
        addresses: vec![a.to_owned()],
        ..invite.clone()
    };
    let c = YahuiClient::from_invites(vec![only(&name)], config(5000)).unwrap();
    let h = hub_until(&c, "a tailnet link", |h| {
        h.connected && h.route == "tailnet"
    });
    assert_eq!(h.address.as_deref(), Some(name.as_str()));
    let m = wait("the machine, direct", || {
        c.machines()
            .into_iter()
            .find(|m| m.reachable && m.route.as_deref() == Some("direct"))
    });
    assert_eq!(m.id, src.machine_id());
    let kept: Vec<String> = c
        .hub_invites()
        .into_iter()
        .flat_map(|i| i.addresses)
        .collect();
    // So does the hello: the client keeps the plain name alone.
    assert_eq!(kept, [name.clone()]);

    // The node stopped: the link through it ends, and a client that knows
    // only the name does not connect.
    stop_node();
    hub_until(&c, "the tailnet link to end", |h| !h.connected);
    c.shutdown();
    let c = YahuiClient::from_invites(vec![only(&name)], config(3000)).unwrap();
    let h = hub_until(&c, "a failed dial", |h| h.last_error.is_some());
    assert!(!h.connected && h.route.is_empty(), "{h:?}");
    c.shutdown();
}

#[test]
fn signing_in_through_the_control_servers_url() {
    let Some(bin) = testnet_bin() else { return };
    let _one = NODE.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::Builder::new().prefix("ytnet").tempdir().unwrap();
    // Nothing listens behind the helper: only the sign-in is looked at.
    let net = TestNet::start(&bin, &dir.path().join("testnet"), "127.0.0.1:9", true);
    let s = start_node(
        &dir.path().join("node"),
        "yahui-test-login",
        &net,
        "needs_login",
    );
    assert!(!s.auth_url.is_empty(), "{s:?}");
    let answer = http_get(&s.auth_url);
    assert!(answer.starts_with("HTTP/"), "{answer:?}");
    let s = status_until("running", |s| s.state == "running");
    assert!(!s.addresses.is_empty(), "{s:?}");
    block(tailnet_logout()).unwrap();
    status_until("needs_login after signing out", |s| {
        s.state == "needs_login"
    });
    stop_node();
}
