//! Media streams (`files.stream`, docs/01-overview/01.04-files.md) through
//! a real hub and source: the client's stream id mapped to the link's and
//! back, a read device inside and outside the workspace roots, a device
//! that never acknowledges, and the throughput directly and through the
//! in-process test relay.
//!
//! Real: the source (fake backend; real files in the test's temp dir), the
//! hub, the client library's connection, and a stream pump as the player's
//! end. Simulated: the workspace (`workspace.create` on the fake backend
//! with a real folder). Throughput is printed (`--nocapture`); the numbers
//! in the docs come from these tests.

mod common;
#[path = "support/testhub.rs"]
mod testhub;

use common::*;
use serde_json::{json, Value};
use std::path::Path;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};
use yahui_client::{CallError, Client};
use yahui_protocol::files::{FileScope, ReadKind};
use yahui_protocol::forward::pump::{Pump, PumpEnd, PumpOptions};
use yahui_protocol::forward::WINDOW;
use yahui_protocol::MachineId;

const MB: usize = 1024 * 1024;

/// A synthetic MP4: an `ftyp` box, then `n` bytes in all.
fn mp4(n: usize) -> Vec<u8> {
    let mut v = b"\0\0\0\x18ftypisom\0\0\x02\0isomiso2\0\0\0\x08free".to_vec();
    v.extend((v.len()..n).map(|i| (i * 31 + i / 997) as u8));
    v
}

/// What a stream handed to the player.
#[derive(Clone, Default)]
struct Got(Arc<Mutex<Vec<u8>>>);

impl Got {
    fn len(&self) -> usize {
        self.0.lock().unwrap().len()
    }
}

impl tokio::io::AsyncWrite for Got {
    fn poll_write(self: Pin<&mut Self>, _: &mut Context<'_>, b: &[u8]) -> Poll<std::io::Result<usize>> {
        self.0.lock().unwrap().extend_from_slice(b);
        Poll::Ready(Ok(b.len()))
    }

    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

/// One `files.stream` with the player's end: it sends no bytes (its `EOF`
/// at once) and acknowledges as its options say.
struct Stream {
    answer: Value,
    got: Got,
    pump: Pump,
    end: tokio::sync::oneshot::Receiver<PumpEnd>,
}

impl Stream {
    /// The bytes and how the stream ended.
    async fn finish(self) -> (Vec<u8>, PumpEnd) {
        let end = tokio::time::timeout(TIMEOUT, self.end)
            .await
            .expect("the stream ends")
            .unwrap();
        let got = std::mem::take(&mut *self.got.0.lock().unwrap());
        (got, end)
    }
}

/// Opens stream `sid` of `cl`'s connection to `m` with `params`.
async fn open(cl: &Client, m: &MachineId, sid: u64, mut params: Value, opts: PumpOptions) -> Result<Stream, CallError> {
    let conn = cl.route_conn(m).unwrap();
    let got = Got::default();
    let (tx, end) = tokio::sync::oneshot::channel();
    let weak = Arc::downgrade(&conn);
    let pump = Pump::with_io(sid, tokio::io::empty(), got.clone(), conn.stream_sink(), opts, Default::default(), move |e| {
        if let Some(c) = weak.upgrade() {
            c.remove_stream(sid);
        }
        let _ = tx.send(e);
    });
    assert!(conn.add_stream(pump.clone()));
    params["stream_id"] = json!(sid);
    match conn.request("files.stream", params).await {
        Ok(answer) => {
            pump.start();
            Ok(Stream { answer, got, pump, end })
        }
        Err(e) => {
            pump.peer_gone("refused");
            Err(e)
        }
    }
}

fn params(m: &MachineId, scope: &FileScope, path: &str, rev: &str, offset: usize, length: Option<usize>) -> Value {
    let mut p = json!({"machine_id": m, "scope": scope, "path": path, "revision": rev, "offset": offset});
    if let Some(l) = length {
        p["length"] = json!(l);
    }
    p
}

/// What `files.read` says of a video: the facts and the revision to stream.
async fn media_revision(cl: &Client, m: &MachineId, scope: &FileScope, path: &str) -> String {
    let r = cl.files_read(m, scope, path, 0, None, None).await.unwrap();
    assert_eq!((r.kind, r.mime.as_deref()), (ReadKind::Media, Some("video/mp4")));
    assert!(r.text.is_none() && r.data_base64.is_none() && r.eof);
    r.revision
}

/// The workspace created on `src` for `folder`: its scope, and the link
/// scope of its first terminal.
async fn workspace(cl: &Client, src: &Src, folder: &Path) -> (FileScope, FileScope) {
    src.apply("workspace.create", json!({"folder": folder.to_str().unwrap()}));
    let label = folder.file_name().unwrap().to_str().unwrap().to_owned();
    let v = wait_catalog(cl, &src.machine_id(), "the workspace", |v| ws_label(&v.state, &label)).await;
    let workspace_id = v.state.workspaces().find(|w| w.label == label).unwrap().id.clone();
    let terminal_id = v.state.terminals().find(|t| t.cwd.as_deref() == folder.to_str()).unwrap().id.clone();
    (
        FileScope::Workspace { workspace_id },
        FileScope::Link { terminal_id: Some(terminal_id), conversation_id: None },
    )
}

/// A source behind a hub of its own, with a control and a read device
/// (fields drop in order: the processes before their directory).
struct Direct {
    ctl: Client,
    ro: Client,
    _h: HubProc,
    s: Src,
    m: MachineId,
    base: std::path::PathBuf,
    _w: World,
}

async fn direct(files: &[(&str, &[u8])]) -> Direct {
    let w = World::new();
    let base = std::fs::canonicalize(w.root()).unwrap();
    for (path, bytes) in files {
        let p = base.join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, bytes).unwrap();
    }
    let s = w.source("S").start();
    let h = w.hub("H", &s, &[]).start();
    let ctl = client(vec![h.device("mac", "control")]);
    let ro = client(vec![h.device("phone", "read")]);
    wait_machines(&ctl, &[s.machine_id()]).await;
    wait_machines(&ro, &[s.machine_id()]).await;
    let m = MachineId::from(s.machine_id());
    Direct { ctl, ro, _h: h, s, m, base, _w: w }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn streams_through_a_hub_for_read_and_control_devices() {
    let clip = mp4(3 * MB + 7);
    let d = direct(&[("proj/clip.mp4", &clip), ("elsewhere/clip.mp4", &clip)]).await;
    let (proj, out) = (d.base.join("proj"), d.base.join("elsewhere/clip.mp4"));
    let (scope, link) = workspace(&d.ctl, &d.s, &proj).await;
    let m = &d.m;
    let rev = media_revision(&d.ro, m, &scope, "clip.mp4").await;

    // A read device inside the root. The client's own id, far from the
    // hub's link ids: the answer and every frame carry it, and the device's
    // ACKs reach the source under the link's id (else the stream would stop
    // after one window).
    let sid = 1_000_003;
    let st = open(&d.ro, m, sid, params(m, &scope, "clip.mp4", &rev, 100_000, Some(2 * MB)), PumpOptions::default())
        .await
        .unwrap();
    let a = &st.answer;
    assert_eq!((a["stream_id"].as_u64(), a["mime"].as_str()), (Some(sid), Some("video/mp4")), "{a}");
    assert_eq!((a["offset"].as_u64(), a["length"].as_u64(), a["size"].as_u64()), (Some(100_000), Some(2 * MB as u64), Some(clip.len() as u64)));
    let (got, end) = st.finish().await;
    assert_eq!(end, PumpEnd::Closed);
    assert!(got == clip[100_000..100_000 + 2 * MB], "{} bytes", got.len());

    // The same file through a link scope, to the end.
    let inside = proj.join("clip.mp4");
    let st = open(&d.ro, m, sid + 1, params(m, &link, inside.to_str().unwrap(), &rev, 3 * MB, None), PumpOptions::default())
        .await
        .unwrap();
    assert_eq!(st.answer["length"].as_u64(), Some(7));
    assert!(st.finish().await == (clip[3 * MB..].to_vec(), PumpEnd::Closed));

    // Outside every root: refused for the read device (passed through as
    // the source's reason), and the hub frees the id; the control device
    // streams it.
    let out_rev = media_revision(&d.ctl, m, &link, out.to_str().unwrap()).await;
    let e = open(&d.ro, m, sid, params(m, &link, out.to_str().unwrap(), &out_rev, 0, None), PumpOptions::default())
        .await
        .err()
        .expect("refused");
    assert_eq!(e.code().as_deref(), Some("forbidden"), "{e:?}");
    let st = open(&d.ro, m, sid, params(m, &scope, "clip.mp4", &rev, 0, Some(10)), PumpOptions::default())
        .await
        .unwrap();
    assert!(st.finish().await == (clip[..10].to_vec(), PumpEnd::Closed));
    let st = open(&d.ctl, m, sid, params(m, &link, out.to_str().unwrap(), &out_rev, 0, None), PumpOptions::default())
        .await
        .unwrap();
    assert!(st.finish().await == (clip.clone(), PumpEnd::Closed));

    // A changed file: the old revision is a conflict.
    std::fs::write(&inside, mp4(MB)).unwrap();
    let e = open(&d.ro, m, sid, params(m, &scope, "clip.mp4", &rev, 0, None), PumpOptions::default())
        .await
        .err()
        .expect("refused");
    assert_eq!(e.code().as_deref(), Some("revision_conflict"), "{e:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_device_that_never_acknowledges_gets_one_window() {
    let clip = mp4(3 * MB);
    let d = direct(&[("proj/clip.mp4", &clip)]).await;
    let (scope, _) = workspace(&d.ctl, &d.s, &d.base.join("proj")).await;
    let m = &d.m;
    let rev = media_revision(&d.ro, m, &scope, "clip.mp4").await;
    let silent = PumpOptions { ack_every: u32::MAX, ..PumpOptions::default() };
    let st = open(&d.ro, m, 5, params(m, &scope, "clip.mp4", &rev, 0, None), silent).await.unwrap();
    let window = WINDOW as usize;
    let deadline = Instant::now() + TIMEOUT;
    while st.got.len() < window {
        assert!(Instant::now() < deadline, "{} bytes", st.got.len());
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(st.got.len(), window, "nothing past the window");
    assert!(!st.pump.is_ended(), "no reset");
    assert!(st.got.0.lock().unwrap()[..] == clip[..window]);
    // The player gives up; another stream on the same connection works.
    st.pump.reset("closed");
    assert_eq!(st.end.await.unwrap(), PumpEnd::Reset { reason: "closed".into(), local: true });
    let st = open(&d.ro, m, 6, params(m, &scope, "clip.mp4", &rev, MB, Some(MB)), PumpOptions::default())
        .await
        .unwrap();
    assert!(st.finish().await == (clip[MB..2 * MB].to_vec(), PumpEnd::Closed));
}

const BIG: usize = 50 * MB;

/// 50 MB in one stream, then ten 64 KiB ranges 40 MB into the file (a
/// player's seek); prints MB/s and the median time of a range.
async fn measure(cl: &Client, m: &MachineId, scope: &FileScope, clip: &[u8], route: &str) {
    let rev = media_revision(cl, m, scope, "big.mp4").await;
    let conn = cl.route_conn(m).unwrap();
    let t = Instant::now();
    let st = open(cl, m, conn.new_stream_id(), params(m, scope, "big.mp4", &rev, 0, None), PumpOptions::default())
        .await
        .unwrap();
    let (got, end) = st.finish().await;
    let secs = t.elapsed().as_secs_f64();
    assert_eq!(end, PumpEnd::Closed);
    assert!(got == clip, "{} of {} bytes", got.len(), clip.len());
    let mut ranges = Vec::new();
    for i in 0..10 {
        let at = 40 * MB + i * 1_000_003;
        let t = Instant::now();
        let st = open(cl, m, conn.new_stream_id(), params(m, scope, "big.mp4", &rev, at, Some(65_536)), PumpOptions::default())
            .await
            .unwrap();
        let (got, end) = st.finish().await;
        ranges.push(t.elapsed());
        assert_eq!(end, PumpEnd::Closed);
        assert!(got == clip[at..at + 65_536]);
    }
    ranges.sort();
    eprintln!(
        "files.stream {route}: 50 MB at {:.0} MB/s; a 64 KiB range 40 MB into the file, request to EOF: median {:.1} ms",
        BIG as f64 / MB as f64 / secs,
        ranges[5].as_secs_f64() * 1000.0
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn fifty_megabytes_through_a_hub() {
    let clip = mp4(BIG);
    let d = direct(&[("proj/big.mp4", &clip)]).await;
    let (scope, _) = workspace(&d.ctl, &d.s, &d.base.join("proj")).await;
    measure(&d.ctl, &d.m, &scope, &clip, "client → hub → bridge → source").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn fifty_megabytes_through_the_relay() {
    use yahui_relay::server::TestRelay;
    let w = World::new();
    let proj = std::fs::canonicalize(w.root()).unwrap().join("proj");
    std::fs::create_dir_all(&proj).unwrap();
    let clip = mp4(BIG);
    std::fs::write(proj.join("big.mp4"), &clip).unwrap();
    let src = w.source("R").start();
    let token = yahui_relay::new_token();
    let relay = TestRelay::start("127.0.0.1:0".parse().unwrap(), vec![yahui_relay::token_sha256(&token)])
        .await
        .unwrap();
    let bridge = src.bridge();
    let label = src.name.clone();
    let h = testhub::TestHub::start_with(move |cfg| {
        cfg.providers = vec![Arc::new(yahui_hub::discovery::LocalProvider { label, herdr_name: None, bridge })];
        cfg.poll_interval = Duration::from_millis(200);
    })
    .await;
    h.listen(true).await;
    let rid = yahui_relay::new_relay_id();
    h.call("hub.set_relay", json!({"url": relay.url(), "token": token, "relay_id": rid}))
        .await
        .unwrap();
    let deadline = Instant::now() + TIMEOUT;
    while h.call("hub.status", json!({})).await.unwrap()["relay"]["state"] != "connected" {
        assert!(Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let (_, t) = h.start_pairing("read", None).await;
    let inv = yahui_client::pair(&t, "Phone", "iPhone", &testhub::opts()).await.unwrap();
    // The phone reaches the hub only through the relay.
    let only_relay = yahui_client::Invite { addresses: vec![], ..inv };
    let mut o = fast_options();
    o.connect.relay_delay = Duration::from_millis(50);
    let cl = Client::start(vec![only_relay], o);
    wait_machines(&cl, &[src.machine_id()]).await;
    assert!(cl.hub_connection(0).unwrap().is_relayed());
    let m = MachineId::from(src.machine_id());
    let (scope, _) = workspace(&cl, &src, &proj).await;
    let (n0, b0) = {
        let s = relay.seen();
        (s.frames.len(), s.bytes)
    };
    measure(&cl, &m, &scope, &clip, "through the in-process test relay").await;
    let (n1, b1) = {
        let s = relay.seen();
        (s.frames.len(), s.bytes)
    };
    // The ten ranges add 640 KiB to the 50 MB.
    let payload = (BIG + 10 * 65_536) as f64;
    eprintln!(
        "files.stream through the relay: {:.1} relay messages per MB, {:.2} relayed bytes per payload byte",
        (n1 - n0) as f64 / (payload / MB as f64),
        (b1 - b0) as f64 / payload
    );
}
