//! The owner's local socket (v0.0.1, the Mac app's built-in hub): a
//! connection from the hub's own OS user is the owner with control
//! permission and no token; a TCP connection never is; another OS user is
//! kept out by the directory's mode and by the peer uid check.

mod common;

use common::*;
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;
use yahui_client::{ConnectError, ConnectOptions, Connection, Invite};

/// A hub with only the local socket (no `--listen`): no TCP port at all.
/// With `tcp`, it also listens on a loopback port the system picks.
struct LocalHub {
    dir: PathBuf,
    state: PathBuf,
    socket: PathBuf,
    tcp: Option<SocketAddr>,
    child: Option<Child>,
}

impl LocalHub {
    fn start(root: &Path, local: &Src, tcp: bool) -> LocalHub {
        let dir = root.join("hub-local");
        std::fs::create_dir_all(&dir).unwrap();
        let state = dir.join("state");
        let socket = dir.join("run/hub.sock");
        let log_path = dir.join("hub.log");
        let log = std::fs::File::create(&log_path).unwrap();
        let mut cmd = Command::new(gateway());
        cmd.args(["hub", "run", "--state-dir"])
            .arg(&state)
            .arg("--listen-unix")
            .arg(&socket)
            .args([
                "--local-bridge",
                &serde_json::to_string(&local.bridge()).unwrap(),
            ])
            .args(["--local-label", "this one"])
            .args(["--herdr-endpoints", "off", "--hc-socket", "off"])
            .args(["--poll-interval-ms", "200", "--backoff-base-ms", "50"])
            .args(["--log-level", "debug"])
            .env_clear()
            .env("HOME", dir.join("home"))
            .env("PATH", std::env::var("PATH").unwrap_or_default())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(log);
        if tcp {
            cmd.args(["--listen", "127.0.0.1:0"]);
        }
        let mut child = cmd.spawn().unwrap();
        let s = socket.clone();
        wait_sync("local socket", || {
            if let Some(st) = child.try_wait().unwrap() {
                panic!("hub exited early: {st}");
            }
            std::os::unix::net::UnixStream::connect(&s).ok()
        });
        let tcp = tcp.then(|| wait_listening(&mut child, &log_path, 0));
        LocalHub {
            dir,
            state,
            socket,
            tcp,
            child: Some(child),
        }
    }

    fn gateway_id(&self) -> String {
        let out = Command::new(gateway())
            .args(["hub", "info", "--state-dir"])
            .arg(&self.state)
            .output()
            .unwrap();
        let v: Value = serde_json::from_slice(&out.stdout).unwrap();
        v["gateway_id"].as_str().unwrap().to_owned()
    }

    fn invite(&self) -> Invite {
        Invite::local(&self.gateway_id(), &self.socket)
    }
}

impl Drop for LocalHub {
    fn drop(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_owner_on_the_local_socket_has_control_without_a_key() {
    let w = World::new();
    let a = w.source("A").start();
    let h = LocalHub::start(w.root(), &a, false);

    // Directory 0700, socket 0600.
    let dm = std::fs::metadata(h.socket.parent().unwrap()).unwrap();
    assert_eq!(dm.mode() & 0o777, 0o700);
    let sm = std::fs::symlink_metadata(&h.socket).unwrap();
    assert_eq!(sm.mode() & 0o777, 0o600);
    // No TCP port: `hub run` recorded no address for invites.
    assert_eq!(
        std::fs::read_to_string(h.state.join("endpoints.json")).ok(),
        None,
        "a hub with only its local socket advertises no address"
    );

    let (conn, _notes) = Connection::connect(&h.invite(), &ConnectOptions::default())
        .await
        .expect("the owner connects without a token");
    assert_eq!(conn.hello["permission"], "control");
    assert_eq!(conn.hello["device_id"], "local-owner");
    // The client offers compressed frames; on the local socket the hub
    // declines (protocol/README.md "Compressed frames").
    assert!(conn.hello.get("compression").is_none(), "{}", conn.hello);
    let caps: Vec<&str> = conn.hello["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(caps.contains(&"command.submit"), "{caps:?}");
    assert!(caps.contains(&"terminal.view"), "{caps:?}");

    // The full client: the machine, its catalog and a command.
    let c = client(vec![h.invite()]);
    wait_machines(&c, &[a.machine_id()]).await;
    let m = c.machines().into_iter().next().unwrap();
    assert_eq!(m.label, "this one");
    let r = conn.request("machines.watch", json!({})).await.unwrap();
    let listed = &r["snapshot"]["machines"][0];
    assert_eq!(listed["hub_key"], "local", "{listed}");
    wait_catalog(&c, &a.machine_id(), "snapshot", |_| true).await;
    let links = conn.request("hub.links", json!({})).await.unwrap();
    assert_eq!(links["links"][0]["key"], "local", "{links}");
    assert_eq!(links["links"][0]["connection"], "online", "{links}");

    // Device changes (the revocation check) never drop the owner.
    let out = Command::new(gateway())
        .args([
            "hub",
            "device",
            "add",
            "--name",
            "x",
            "--permission",
            "read",
            "--public-key",
            &yahui_client::DeviceKey::generate()
                .unwrap()
                .public_key_base64(),
        ])
        .args(["--address", "127.0.0.1:1", "--state-dir"])
        .arg(&h.state)
        .output()
        .unwrap();
    assert!(out.status.success());
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert!(
        !conn.is_closed(),
        "the owner was disconnected by a device change"
    );
    conn.request("hub.links", json!({})).await.unwrap();
    c.shutdown();
    let _ = h.dir.clone();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn tcp_never_gets_the_owners_trust() {
    let w = World::new();
    let a = w.source("A").start();
    let h = LocalHub::start(w.root(), &a, true);
    let addr = h.tcp.unwrap().to_string();
    let info: Value = {
        let out = Command::new(gateway())
            .args(["hub", "info", "--state-dir"])
            .arg(&h.state)
            .output()
            .unwrap();
        serde_json::from_slice(&out.stdout).unwrap()
    };
    // The owner's invite shape over TCP: the device id the local socket
    // reports, no token. Refused.
    let mut forged = h.invite();
    forged.addresses = vec![addr.clone()];
    forged.cert_sha256 = info["cert_sha256"].as_str().unwrap().to_owned();
    forged.device_key = yahui_client::DeviceKey::generate().unwrap().to_base64();
    match Connection::connect(&forged, &ConnectOptions::default()).await {
        Err(ConnectError::NotAccepted(_)) => {}
        Err(e) => panic!("expected a refusal, got {e}"),
        Ok(_) => panic!("a TCP connection with an unpaired key got in"),
    }
    // A paired device over TCP still works, with its own permission.
    let key = yahui_client::DeviceKey::generate().unwrap();
    let out = Command::new(gateway())
        .args([
            "hub",
            "device",
            "add",
            "--name",
            "r",
            "--permission",
            "read",
            "--public-key",
            &key.public_key_base64(),
        ])
        .args(["--address", &addr, "--state-dir"])
        .arg(&h.state)
        .output()
        .unwrap();
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    let invite = Invite {
        gateway_id: v["gateway_id"].as_str().unwrap().into(),
        addresses: vec![addr],
        cert_sha256: v["cert_sha256"].as_str().unwrap().into(),
        device_id: v["device_id"].as_str().unwrap().into(),
        device_key: key.to_base64(),
        permission: yahui_protocol::jsonrpc::Permission::Read,
        hub_name: String::new(),
        manager: String::new(),
        relay: None,
    };
    let (conn, _) = Connection::connect(&invite, &ConnectOptions::default())
        .await
        .unwrap();
    assert_eq!(conn.hello["permission"], "read");
}

fn euid() -> u32 {
    // SAFETY: no preconditions.
    unsafe { libc::geteuid() }
}

const NOBODY: u32 = 65534;

/// Another OS user cannot reach the hub: the directory (0700) stops it
/// before connect; and if it reached the socket (root does: it ignores file
/// modes), the hub refuses the peer's uid before reading its hello. Needs
/// root to play two users; skipped otherwise.
#[test]
fn another_os_user_is_kept_out() {
    if euid() != 0 {
        eprintln!("skipped: needs root to act as two OS users");
        return;
    }
    let w = World::new();
    let a = w.source("A").start();
    let h = LocalHub::start(w.root(), &a, false);
    // Everything above the hub's own run directory open to others: only
    // that directory (0700) and the socket (0600) keep `nobody` out.
    for p in [w.root(), h.dir.as_path()] {
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    // 1. `nobody` connecting to root's hub: refused by the directory mode.
    let script = format!(
        "import socket,sys\ns=socket.socket(socket.AF_UNIX)\ntry:\n s.connect({:?})\n print('connected')\nexcept OSError as e:\n print('refused', e.errno)\n",
        h.socket.display().to_string()
    );
    let out = std::process::Command::new("python3")
        .args(["-I", "-c", &script])
        .uid(NOBODY)
        .output()
        .expect("python3");
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(
        said.starts_with("refused"),
        "nobody reached the socket: {said}"
    );
    drop(h);

    // 2. A hub run by `nobody`, reached by root (who passes the modes): the
    //    uid check refuses it.
    let dir = w.root().join("nobody-hub");
    std::fs::create_dir_all(dir.join("home")).unwrap();
    for p in [w.root(), dir.as_path()] {
        let _ = std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755));
    }
    chown(&dir, NOBODY);
    chown(&dir.join("home"), NOBODY);
    let socket = dir.join("run/hub.sock");
    let log = std::fs::File::create(w.root().join("nobody-hub.log")).unwrap();
    let mut child = std::process::Command::new(gateway())
        .args(["hub", "run", "--state-dir"])
        .arg(dir.join("state"))
        .arg("--listen-unix")
        .arg(&socket)
        .args([
            "--no-local",
            "--herdr-endpoints",
            "off",
            "--hc-socket",
            "off",
        ])
        .env_clear()
        .env("HOME", dir.join("home"))
        .uid(NOBODY)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(log)
        .spawn()
        .unwrap();
    let s = socket.clone();
    wait_sync("nobody's hub", || {
        if let Some(st) = child.try_wait().unwrap() {
            panic!("nobody's hub exited: {st}");
        }
        std::os::unix::net::UnixStream::connect(&s).ok()
    });
    let rt = tokio::runtime::Runtime::new().unwrap();
    let invite = Invite::local("whatever", &socket);
    let r = rt.block_on(Connection::connect(&invite, &ConnectOptions::default()));
    let _ = child.kill();
    let _ = child.wait();
    match r {
        Ok(_) => panic!("root got into nobody's hub"),
        Err(e) => {
            let log = std::fs::read_to_string(w.root().join("nobody-hub.log")).unwrap();
            assert!(log.contains("not the hub's own user"), "{e}; log: {log}");
        }
    }
}

fn chown(p: &Path, uid: u32) {
    let c = std::ffi::CString::new(p.as_os_str().as_encoded_bytes()).unwrap();
    // SAFETY: valid NUL-terminated path.
    assert_eq!(
        unsafe { libc::chown(c.as_ptr(), uid, uid) },
        0,
        "chown {}",
        p.display()
    );
}

use std::os::unix::process::CommandExt;
