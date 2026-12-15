//! Forwarded bytes a hub holds are bounded per client connection, not only
//! per stream (`yahui_hub::budget`): a client that opens many forwarded
//! connections and stops reading its own connection makes the hub stop
//! reading the source once the client's cap is reached; nothing is
//! dropped (the data that follows is contiguous), and a client that takes
//! nothing for the stall timeout is disconnected instead of holding the
//! source's link for everyone.
//!
//! The client here is a raw one on the hub's local socket, so it can stop
//! reading its socket (the client library always reads).

mod common;
#[path = "support/testhub.rs"]
mod testhub;

use common::*;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::Write;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;
use yahui_protocol::forward::{
    ack_frame, decode, is_stream_frame, FrameKind, CHUNK_MAX, STREAM_HEADER_LEN,
};
use yahui_protocol::frame::{read_frame, write_frame};

const KB: usize = 1024;
const MB: usize = 1024 * KB;
const CLIENT_CAP: usize = 2 * MB;

fn pattern(offset: u64) -> u8 {
    (offset % 251) as u8
}

/// A server that writes a known byte pattern on every connection, as fast
/// as it is read.
async fn firehose() -> (u16, Arc<AtomicU64>) {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let written = Arc::new(AtomicU64::new(0));
    let w = written.clone();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            let w = w.clone();
            tokio::spawn(async move {
                let mut off = 0u64;
                let mut buf = vec![0u8; 32 * KB];
                loop {
                    for (i, b) in buf.iter_mut().enumerate() {
                        *b = pattern(off + i as u64);
                    }
                    if s.write_all(&buf).await.is_err() {
                        return;
                    }
                    off += buf.len() as u64;
                    w.fetch_add(buf.len() as u64, Ordering::Relaxed);
                }
            });
        }
    });
    (port, written)
}

/// A raw client on the hub's local socket (blocking I/O).
struct Raw {
    s: UnixStream,
    /// Bytes received (and checked) per stream.
    got: HashMap<u64, u64>,
    /// Bytes received and not acknowledged yet, per stream.
    unacked: HashMap<u64, u32>,
}

impl Raw {
    fn connect(sock: &Path) -> Raw {
        let mut s = UnixStream::connect(sock).unwrap();
        s.set_read_timeout(Some(TIMEOUT)).unwrap();
        let hello = json!({"jsonrpc": "2.0", "id": "hello", "method": "session.hello", "params": {
            "protocols": yahui_protocol::version::supported_ranges(),
            "device_id": "local-owner",
            "client": {"platform": "test", "version": "0"}}});
        write_frame(&mut s, &serde_json::to_vec(&hello).unwrap()).unwrap();
        let mut r = Raw {
            s,
            got: HashMap::new(),
            unacked: HashMap::new(),
        };
        let v = r.until_response("hello", false);
        assert!(v.get("error").is_none(), "{v}");
        r
    }

    /// Opens forwarded connections `ids` to `port` of `machine`; returns
    /// once every one is answered (data read meanwhile is checked, not
    /// acknowledged).
    fn open(&mut self, machine: &str, port: u16, ids: std::ops::Range<u64>) {
        for id in ids.clone() {
            let req = json!({"jsonrpc": "2.0", "id": format!("c{id}"), "method": "forward.connect",
                             "params": {"machine_id": machine, "port": port, "stream_id": id}});
            write_frame(&mut self.s, &serde_json::to_vec(&req).unwrap()).unwrap();
        }
        let mut left: std::collections::BTreeSet<String> =
            ids.clone().map(|id| format!("c{id}")).collect();
        while !left.is_empty() {
            if let Some(v) = self.read_one(false) {
                if let Some(id) = v["id"].as_str() {
                    assert!(v.get("error").is_none(), "{v}");
                    left.remove(id);
                }
            }
        }
        for id in ids {
            self.got.entry(id).or_insert(0);
        }
    }

    /// Reads one frame: a stream frame is checked (and acknowledged when
    /// `ack`); JSON is returned.
    fn read_one(&mut self, ack: bool) -> Option<Value> {
        let f = read_frame(&mut self.s).unwrap().expect("the hub closed");
        if !is_stream_frame(&f) {
            return Some(serde_json::from_slice(&f).unwrap());
        }
        let fr = decode(&f).unwrap();
        match fr.kind {
            FrameKind::Data => {
                let off = self.got.entry(fr.stream_id).or_insert(0);
                for (i, b) in fr.body.iter().enumerate() {
                    assert_eq!(
                        *b,
                        pattern(*off + i as u64),
                        "stream {} byte {}: data lost or reordered",
                        fr.stream_id,
                        *off + i as u64
                    );
                }
                *off += fr.body.len() as u64;
                *self.unacked.entry(fr.stream_id).or_insert(0) += fr.body.len() as u32;
                if ack {
                    self.ack_all();
                }
            }
            FrameKind::Reset => panic!(
                "stream {} reset: {:?}",
                fr.stream_id,
                String::from_utf8_lossy(fr.body)
            ),
            _ => {}
        }
        None
    }

    /// Acknowledges everything received so far.
    fn ack_all(&mut self) {
        for (id, n) in std::mem::take(&mut self.unacked) {
            if n > 0 {
                write_frame(&mut self.s, &ack_frame(id, n)).unwrap();
            }
        }
    }

    fn until_response(&mut self, id: &str, ack: bool) -> Value {
        loop {
            if let Some(v) = self.read_one(ack) {
                if v["id"] == id {
                    return v;
                }
            }
        }
    }
}

/// Waits until the hub's held bytes stop growing; returns them.
async fn settled(h: &testhub::TestHub) -> usize {
    let mut last = usize::MAX;
    let deadline = Instant::now() + TIMEOUT;
    loop {
        tokio::time::sleep(Duration::from_millis(300)).await;
        let now = h.hub.forward_buffered();
        if now == last {
            return now;
        }
        assert!(Instant::now() < deadline, "never settled ({now})");
        last = now;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stalled_streams_hold_bounded_bytes_and_lose_none() {
    let w = World::new();
    let src = w.source("A").start();
    let bridge = src.bridge();
    let h = testhub::TestHub::start_with(move |cfg| {
        cfg.providers = vec![Arc::new(yahui_hub::discovery::LocalProvider {
            label: "A".into(),
            herdr_name: None,
            bridge,
        })];
        cfg.poll_interval = Duration::from_millis(200);
        cfg.forward_client_bytes = CLIENT_CAP;
        cfg.link.forward_stall = Duration::from_secs(6);
    })
    .await;
    let sock = h._dir.path().join("run/hub.sock");
    let m = src.machine_id();
    let deadline = Instant::now() + TIMEOUT;
    while !h.call("hub.links", json!({})).await.unwrap()["links"]
        .as_array()
        .unwrap()
        .iter()
        .any(|l| l["machine_id"] == m.as_str())
    {
        assert!(Instant::now() < deadline, "the link never came up");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let (port, written) = firehose().await;
    let slack = CHUNK_MAX + STREAM_HEADER_LEN;

    // 32 streams could put 32 windows (8 MiB) into the hub towards a
    // client that does not read; the client's cap holds it at 2 MiB.
    let mut c1 = tokio::task::block_in_place(|| {
        let mut c = Raw::connect(&sock);
        c.open(&m, port, 1..33);
        c
    });
    let held = settled(&h).await;
    eprintln!(
        "stalled: the hub holds {} KiB (cap {} KiB); the server wrote {} KiB",
        held / KB,
        CLIENT_CAP / KB,
        written.load(Ordering::Relaxed) / KB as u64
    );
    assert!(held <= CLIENT_CAP + slack, "{held} bytes held");
    assert!(held >= CLIENT_CAP / 2, "the cap was never reached: {held}");

    // Reading again: every stream goes on where it stopped (checked byte
    // by byte), at least 1 MiB more each.
    tokio::task::block_in_place(|| {
        let before = c1.got.clone();
        let deadline = Instant::now() + TIMEOUT;
        while !c1.got.iter().all(|(id, n)| *n >= before[id] + MB as u64) {
            assert!(
                Instant::now() < deadline,
                "the streams did not resume: {before:?} -> {:?}",
                c1.got
            );
            c1.read_one(true);
        }
    });

    // It stops reading again: the link waits for it for the stall timeout,
    // then it is disconnected, and another client's streams run.
    let held = settled(&h).await;
    assert!(held <= CLIENT_CAP + slack, "{held} bytes held");
    let mut c2 = tokio::task::block_in_place(|| {
        let mut c = Raw::connect(&sock);
        c.open(&m, port, 1..3);
        let deadline = Instant::now() + TIMEOUT;
        while !c.got.values().all(|n| *n >= MB as u64) {
            assert!(Instant::now() < deadline, "the second client got nothing");
            c.read_one(true);
        }
        c
    });
    tokio::task::block_in_place(|| {
        // The first one's connection was closed by the hub.
        // macOS refuses the option (EINVAL) on a socket its peer has already reset: closed.
        let r = match c1.s.set_read_timeout(Some(Duration::from_secs(5))) {
            Err(e) if e.kind() == std::io::ErrorKind::InvalidInput => Ok(0),
            other => {
                other.unwrap();
                let mut buf = Vec::new();
                std::io::Read::read_to_end(&mut c1.s, &mut buf)
            }
        };
        assert!(
            r.is_ok()
                || r.as_ref()
                    .is_err_and(|e| e.kind() == std::io::ErrorKind::ConnectionReset),
            "the stalled client was not disconnected: {r:?}"
        );
        let _ = c2.s.flush();
    });
    drop(c2);
    let deadline = Instant::now() + TIMEOUT;
    while h.hub.forward_buffered() > 0 {
        assert!(
            Instant::now() < deadline,
            "{} bytes still held with every client gone",
            h.hub.forward_buffered()
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}
