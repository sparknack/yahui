//! `yahui forward` against a machine behind a hub: the local URL serves
//! the machine's port until the process ends; a refused port and a read
//! device fail with their codes.

#[path = "../../yahui-hub/tests/common/mod.rs"]
mod common;

use common::*;
use serde_json::Value;
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Command, Stdio};

const YAHUI: &str = env!("CARGO_BIN_EXE_yahui");

/// A one-answer HTTP server (a thread) on the machine's loopback.
fn http() -> u16 {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { return };
            let mut b = [0u8; 4096];
            let n = s.read(&mut b).unwrap_or(0);
            let req = String::from_utf8_lossy(&b[..n]).into_owned();
            let path = req.split(' ').nth(1).unwrap_or("/").to_owned();
            let body = format!("from the machine: {path}");
            let _ = write!(
                s,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    port
}

fn get(port: u16, path: &str) -> String {
    let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    write!(s, "GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).unwrap();
    out.split("\r\n\r\n").nth(1).unwrap_or_default().to_owned()
}

#[test]
fn forward_until_terminated() {
    let w = World::new();
    let a = w.source("A").start();
    let b = w.source("B").start();
    let ha = w.hub("HA", &a, &[&b]).start();
    let write_hubs = |name: &str, perm: &str| {
        let p = w.root().join(name);
        std::fs::write(
            &p,
            serde_json::to_string(&vec![ha.device("cli", perm)]).unwrap(),
        )
        .unwrap();
        p
    };
    let hubs = write_hubs("ctl.json", "control");
    let port = http();

    let mut child = Command::new(YAHUI)
        .arg("--hubs")
        .arg(&hubs)
        .args(["forward", "B", &port.to_string()])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let first: Value = serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
    assert_eq!(first["type"], "forward");
    assert_eq!(first["remote_port"], port);
    let lp = first["local_port"].as_u64().unwrap() as u16;
    assert_eq!(first["local_url"], format!("http://localhost:{lp}/"));
    assert_eq!(get(lp, "/x?y=1"), "from the machine: /x?y=1");
    // Counts follow as change lines.
    let counted = lines.by_ref().map_while(Result::ok).find(|l| {
        let v: Value = serde_json::from_str(l).unwrap();
        v["type"] == "changed" && v["total_connections"] == 1
    });
    assert!(counted.is_some());
    // SIGTERM ends it, and the port with it.
    // SAFETY: a signal to our own child.
    unsafe { libc::kill(child.id() as i32, libc::SIGTERM) };
    let st = child.wait().unwrap();
    assert!(st.success(), "{st}");
    assert!(std::net::TcpStream::connect(("127.0.0.1", lp)).is_err());

    // A port nothing listens on, with an explicit local port.
    let free = || {
        std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port()
    };
    let (closed, local) = (free(), free());
    let o = Command::new(YAHUI)
        .arg("--hubs")
        .arg(&hubs)
        .args([
            "forward",
            "B",
            &closed.to_string(),
            "--local",
            &local.to_string(),
        ])
        .output()
        .unwrap();
    assert!(!o.status.success());
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("connection_refused"), "{err}");

    // A read device may not forward.
    let ro = write_hubs("ro.json", "read");
    let o = Command::new(YAHUI)
        .arg("--hubs")
        .arg(&ro)
        .args(["forward", "B", &port.to_string(), "--for", "1"])
        .output()
        .unwrap();
    assert!(!o.status.success());
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("forbidden"), "{err}");
}
