//! Port forwarding (`forward.*`, docs/01-overview/01.06-forwarding.md)
//! through real hubs and sources: a machine behind the hub's bridge (as an
//! ssh machine is), two hubs sharing one source, a hub on a relay. The
//! "remote" services are a tiny HTTP server and an echo server on this
//! computer's loopback; the source connects to them as it would to a dev
//! server, the client library's listener takes another local port (the
//! remote one is in use here, by the very service), which is the "local
//! port taken" case.
//!
//! Throughput and latency are printed (`--nocapture`); the numbers in the
//! docs come from these tests.

mod common;
#[path = "support/fwd.rs"]
mod fwd;
#[path = "support/testhub.rs"]
mod testhub;

use common::*;
use fwd::*;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use yahui_client::{ForwardEvent, ForwardState, LinkOpen};
use yahui_protocol::MachineId;

const MB: u64 = 1024 * 1024;

/// The tests of this file run one at a time: each checks that a stopped
/// forward's port is closed, which another test's listener could take.
fn serial() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

async fn wait_state(c: &yahui_client::Client, id: &str, want: impl Fn(&ForwardState) -> bool) {
    let ok = c
        .wait_for(TIMEOUT, |c| {
            c.forward_info(id).filter(|f| want(&f.state)).map(|_| ())
        })
        .await;
    assert!(ok.is_some(), "forward {id}: {:?}", c.forward_info(id));
}

/// Whether nothing accepts on `port` any more (a stopped listener closes
/// as soon as its task sees the stop).
async fn port_closes(port: u16) -> bool {
    for _ in 0..100 {
        if TcpStream::connect(("127.0.0.1", port)).await.is_err() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    false
}

/// Downloads `n` bytes through `port` (GET /big); returns MB/s.
async fn download(port: u16, n: u64) -> f64 {
    let t = Instant::now();
    let (status, body) = get(port, &format!("/big?n={n}")).await;
    assert!(status.contains("200"), "{status}");
    assert_eq!(body.len() as u64, n);
    n as f64 / MB as f64 / t.elapsed().as_secs_f64()
}

/// Mean echo round trip of 32 bytes over `port` (µs).
async fn echo_rtt(port: u16, rounds: u32) -> f64 {
    let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    s.set_nodelay(true).unwrap();
    echo_round(&mut s, b"warm").await;
    let t = Instant::now();
    for i in 0..rounds {
        echo_round(&mut s, format!("{i:032}").as_bytes()).await;
    }
    t.elapsed().as_micros() as f64 / f64::from(rounds)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn forwards_of_a_bridged_machine() {
    let _serial = serial();
    let w = World::new();
    let a = w.source("A").start();
    let b = w.source("B").start();
    let ha = w.hub("HA", &a, &[&b]).start();
    let ctl = client(vec![ha.device("mac", "control")]);
    let ro = client(vec![ha.device("phone", "read")]);
    let mb = MachineId::from(b.machine_id());
    wait_machines(&ctl, &[a.machine_id(), b.machine_id()]).await;
    wait_machines(&ro, &[a.machine_id(), b.machine_id()]).await;
    let http = Http::start().await;
    let echo = Echo::start().await;
    let mut events = ctl.subscribe_forwards();

    // A link in a message of machine B: forwarded, rewritten. The remote
    // port is taken here (by the server itself), so another one is used.
    let url = format!("http://localhost:{}/app?x=1#top", http.port);
    let LinkOpen::Forwarded {
        url: local,
        forward,
    } = ctl.open_link(&mb, &url, false).await.unwrap()
    else {
        panic!("not forwarded")
    };
    assert_eq!(forward.state, ForwardState::Active);
    assert_eq!(forward.remote_port, http.port);
    assert_ne!(
        forward.local_port, http.port,
        "a served port is never shadowed"
    );
    assert!(forward.local_port > http.port && forward.local_port <= http.port + 32);
    assert_eq!(
        local,
        format!("http://localhost:{}/app?x=1#top", forward.local_port)
    );
    // The same link on this machine itself, or another host: as is.
    assert_eq!(
        ctl.open_link(&mb, &url, true).await.unwrap(),
        LinkOpen::AsIs { url: url.clone() }
    );
    let lp = forward.local_port;
    let (status, body) = get(lp, "/app?x=1").await;
    assert!(status.contains("200"), "{status}");
    assert_eq!(body, b"hello /app?x=1");
    // The second click reuses it.
    let again = ctl.forward_open(&mb, http.port, None).await.unwrap();
    assert_eq!(
        (again.id.as_str(), again.local_port),
        (forward.id.as_str(), lp)
    );
    assert_eq!(ctl.forwards().len(), 1);
    // Events: starting, then active.
    let mut seen = Vec::new();
    while let Ok(ForwardEvent::Changed(f)) = events.try_recv() {
        seen.push(f.state);
    }
    assert_eq!(
        seen[..2],
        [ForwardState::Starting, ForwardState::Active],
        "{seen:?}"
    );

    // Many concurrent streams.
    let t = Instant::now();
    let gets: Vec<_> = (0..32)
        .map(|i| tokio::spawn(async move { get(lp, &format!("/c{i}")).await }))
        .collect();
    for (i, g) in gets.into_iter().enumerate() {
        let (_, body) = g.await.unwrap();
        assert_eq!(body, format!("hello /c{i}").as_bytes());
    }
    eprintln!("32 concurrent GETs through the forward: {:?}", t.elapsed());

    // Large download: throughput, and back-pressure with a stalled reader.
    let direct = download(http.port, 50 * MB).await;
    let through = download(lp, 50 * MB).await;
    eprintln!(
        "download 50 MB: direct {direct:.0} MB/s, through the forward (bridge) {through:.0} MB/s"
    );
    let hub_rss = rss(ha.pid().unwrap());
    let before = http.big_written.load(Ordering::Relaxed);
    let mut s = TcpStream::connect(("127.0.0.1", lp)).await.unwrap();
    s.write_all(b"GET /big?n=52428800 HTTP/1.1\r\nHost: x\r\n\r\n")
        .await
        .unwrap();
    let mut got = response_head(&mut s).await.len() as u64;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let written = http.big_written.load(Ordering::Relaxed) - before;
    eprintln!(
        "stalled reader: the server could write {:.1} MB of 50 (socket buffers + windows)",
        written as f64 / MB as f64
    );
    assert!(
        written < 30 * MB,
        "no back-pressure: {written} bytes written"
    );
    if let (Some(r0), Some(r1)) = (hub_rss, rss(ha.pid().unwrap())) {
        eprintln!("hub RSS {} MB → {} MB", r0 / MB, r1 / MB);
        assert!(r1 < r0 + 32 * MB, "hub memory grew: {r0} → {r1}");
    }
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = s.read(&mut buf).await.unwrap();
        if n == 0 {
            break;
        }
        got += n as u64;
    }
    assert_eq!(got, 50 * MB);

    // Upload with a server that does not read for a while.
    let mut s = TcpStream::connect(("127.0.0.1", lp)).await.unwrap();
    s.write_all(
        format!(
            "POST /upload?slow HTTP/1.1\r\nHost: x\r\nContent-Length: {}\r\n\r\n",
            50 * MB
        )
        .as_bytes(),
    )
    .await
    .unwrap();
    let (mut r, mut wr) = s.into_split();
    let sent = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    let sent2 = sent.clone();
    let up = tokio::spawn(async move {
        let chunk = vec![b'u'; 64 * 1024];
        for _ in 0..(50 * MB / chunk.len() as u64) {
            wr.write_all(&chunk).await.unwrap();
            sent2.fetch_add(chunk.len() as u64, Ordering::Relaxed);
        }
        wr
    });
    tokio::time::sleep(Duration::from_millis(1000)).await;
    let early = sent.load(Ordering::Relaxed);
    eprintln!(
        "stalled server: the uploader could write {:.1} MB of 50",
        early as f64 / MB as f64
    );
    assert!(early < 30 * MB, "no back-pressure on upload: {early}");
    let t = Instant::now();
    let _wr = up.await.unwrap();
    let mut answer = Vec::new();
    r.read_to_end(&mut answer).await.unwrap();
    assert!(
        String::from_utf8_lossy(&answer).ends_with(&(50 * MB).to_string()),
        "{}",
        String::from_utf8_lossy(&answer)
    );
    eprintln!("upload 50 MB after the stall: {:?}", t.elapsed());

    // A long-lived bidirectional stream (WebSocket-like) and the latency
    // a forward adds.
    let ef = ctl.forward_open(&mb, echo.port, None).await.unwrap();
    let direct = echo_rtt(echo.port, 300).await;
    let through = echo_rtt(ef.local_port, 300).await;
    // For comparison: a JSON request that goes as far (the source answers).
    let conn = ctl.route_conn(&mb).unwrap();
    let t = Instant::now();
    for _ in 0..100 {
        conn.request(
            "forward.probe",
            serde_json::json!({"machine_id": mb, "port": echo.port}),
        )
        .await
        .unwrap();
    }
    let json_rtt = t.elapsed().as_micros() as f64 / 100.0;
    eprintln!(
        "echo round trip: direct {direct:.0} µs, through the forward {through:.0} µs (+{:.0} µs); a forward.probe round trip (JSON, the source connects and closes) {json_rtt:.0} µs",
        through - direct
    );
    let mut ws = TcpStream::connect(("127.0.0.1", ef.local_port))
        .await
        .unwrap();
    for i in 0..50 {
        echo_round(&mut ws, format!("frame {i}").as_bytes()).await;
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    // Half close: what was sent still comes back, then the end.
    ws.write_all(b"last").await.unwrap();
    ws.shutdown().await.unwrap();
    let mut tail = Vec::new();
    ws.read_to_end(&mut tail).await.unwrap();
    assert_eq!(tail, b"last");
    let info = ctl
        .wait_for(TIMEOUT, |c| {
            c.forward_info(&ef.id)
                .filter(|f| f.open_connections == 0 && f.total_connections == 2)
        })
        .await
        .expect("connections counted and closed");
    assert!(info.bytes_in > 0 && info.bytes_out > 0, "{info:?}");

    // Nothing listens on the remote port: refused at create, the forward
    // is listed as failed, and nothing local is opened instead. No local
    // port given: on one computer the listener would take the free remote
    // port, so the probe must come before it (else it reaches the listener).
    let free = || {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let closed = free();
    let e = ctl
        .forward_open(&mb, closed, None)
        .await
        .unwrap_err();
    assert_eq!(e.code(), "connection_refused", "{e}");
    let failed = ctl
        .forwards()
        .into_iter()
        .find(|f| f.remote_port == closed)
        .unwrap();
    assert_eq!(
        failed.state,
        ForwardState::Failed {
            reason: "connection_refused".into()
        }
    );
    // ... and per connection, once the remote service went away.
    let gone = Echo::start().await;
    let gf = ctl.forward_open(&mb, gone.port, None).await.unwrap();
    drop(gone);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(closed_soon(gf.local_port).await);
    ctl.wait_for(TIMEOUT, |c| {
        c.forward_info(&gf.id).filter(|f| {
            f.last_error
                .as_ref()
                .is_some_and(|e| e.code == "connection_refused")
        })
    })
    .await
    .expect("connection_refused recorded");
    // Opening a failed forward again retries it.
    assert_eq!(
        ctl.forward_open(&mb, closed, None)
            .await
            .unwrap_err()
            .code(),
        "connection_refused"
    );
    // Nothing was left listening on this computer for it.
    assert!(TcpStream::connect(("127.0.0.1", closed)).await.is_err());

    // A read device may not forward.
    let e = ro.forward_open(&mb, http.port, None).await.unwrap_err();
    assert_eq!(e.code(), "forbidden", "{e}");

    // Limits: open connections per forward.
    let mut held = Vec::new();
    for i in 0..yahui_protocol::forward::STREAMS_PER_FORWARD_MAX {
        let mut s = TcpStream::connect(("127.0.0.1", ef.local_port))
            .await
            .unwrap();
        echo_round(&mut s, format!("hold {i}").as_bytes()).await;
        held.push(s);
    }
    assert!(closed_soon(ef.local_port).await, "the 65th is refused");
    assert_eq!(
        ctl.forward_info(&ef.id).unwrap().last_error.unwrap().code,
        "resource_limit"
    );
    drop(held);
    ctl.wait_for(TIMEOUT, |c| {
        c.forward_info(&ef.id).filter(|f| f.open_connections == 0)
    })
    .await
    .unwrap();
    // ... and forwards per client.
    let mut servers = Vec::new();
    let live = ctl
        .forwards()
        .iter()
        .filter(|f| !matches!(f.state, ForwardState::Failed { .. }))
        .count();
    for _ in live..yahui_protocol::forward::FORWARDS_MAX {
        let e = Echo::start().await;
        ctl.forward_open(&mb, e.port, None).await.unwrap();
        servers.push(e);
    }
    let extra = Echo::start().await;
    assert_eq!(
        ctl.forward_open(&mb, extra.port, None)
            .await
            .unwrap_err()
            .code(),
        "resource_limit"
    );
    // Stopping one frees a slot; its listener is gone.
    assert!(ctl.forward_stop(&ef.id));
    assert!(ctl.forward_info(&ef.id).is_none());
    assert!(port_closes(ef.local_port).await);
    ctl.forward_open(&mb, extra.port, None).await.unwrap();

    // Client gone: every listener closes with it.
    ctl.shutdown();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(port_closes(lp).await);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_forward_outlives_its_route_and_ends_with_its_machine() {
    let _serial = serial();
    let w = World::new();
    let a = w.source("A").start();
    let mut b = w.source("B").start();
    let ha = w.hub("HA", &a, &[&b]).start();
    let ctl = client(vec![ha.device("mac", "control")]);
    let mb = MachineId::from(b.machine_id());
    wait_machines(&ctl, &[a.machine_id(), b.machine_id()]).await;
    let echo = Echo::start().await;
    let f = ctl.forward_open(&mb, echo.port, None).await.unwrap();
    let mut open = TcpStream::connect(("127.0.0.1", f.local_port))
        .await
        .unwrap();
    echo_round(&mut open, b"before").await;

    // The machine's link goes away (bridge and source gone): the open
    // connection breaks, the listener stays, the forward reconnects.
    b.kill();
    wait_state(&ctl, &f.id, |s| *s == ForwardState::Reconnecting).await;
    let mut tmp = [0u8; 8];
    let r = tokio::time::timeout(TIMEOUT, open.read(&mut tmp))
        .await
        .unwrap();
    assert!(
        matches!(r, Ok(0) | Err(_)),
        "the open connection broke: {r:?}"
    );
    assert!(
        ctl.forward_info(&f.id)
            .unwrap()
            .last_error
            .is_some_and(|e| e.code == "runtime_offline"),
        "{:?}",
        ctl.forward_info(&f.id)
    );
    // A connection made while the machine is away waits for the route.
    let early = TcpStream::connect(("127.0.0.1", f.local_port))
        .await
        .unwrap();
    b.restart();
    wait_state(&ctl, &f.id, |s| *s == ForwardState::Active).await;
    let mut early = early;
    echo_round(&mut early, b"waited for the route").await;
    let mut s = TcpStream::connect(("127.0.0.1", f.local_port))
        .await
        .unwrap();
    echo_round(&mut s, b"after").await;
    assert_eq!(ctl.forward_info(&f.id).unwrap().local_port, f.local_port);
    drop((s, early));

    // The user removes the machine: the forward stops, its port closes.
    let mut events = ctl.subscribe_forwards();
    ctl.forget_machine(&mb);
    assert!(ctl.forward_info(&f.id).is_none());
    let ev = tokio::time::timeout(TIMEOUT, events.recv())
        .await
        .unwrap()
        .unwrap();
    let ForwardEvent::Changed(info) = ev;
    assert_eq!(info.state, ForwardState::Stopped);
    assert_eq!(info.last_error.unwrap().code, "machine_removed");
    assert!(port_closes(f.local_port).await);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_forward_through_two_hubs_moves_with_the_route() {
    let _serial = serial();
    let w = World::new();
    let a = w.source("A").start();
    let c = w.source("C").start();
    let b = w.source("B").start();
    let mut ha = w.hub("HA", &a, &[&b]).start();
    let mut hc = w.hub("HC", &c, &[&b]).start();
    let all = [a.machine_id(), b.machine_id(), c.machine_id()];
    wait_hub_online(&ha, &[a.machine_id(), b.machine_id()]).await;
    wait_hub_online(&hc, &[c.machine_id(), b.machine_id()]).await;
    let cl = client(vec![
        ha.device("mac", "control"),
        hc.device("mac", "control"),
    ]);
    wait_machines(&cl, &all).await;
    let mb = MachineId::from(b.machine_id());
    let http = Http::start().await;
    let f = cl.forward_open(&mb, http.port, None).await.unwrap();
    assert_eq!(get(f.local_port, "/one").await.1, b"hello /one");
    // The selected hub dies: the route moves to the other one, the
    // listener stays and new connections use the new route.
    let sel = cl.machine(&mb).unwrap().selected_hub.unwrap();
    if sel == 0 {
        ha.kill();
    } else {
        hc.kill();
    }
    cl.wait_for(TIMEOUT, |c| {
        c.machine(&mb)
            .and_then(|m| m.selected_hub)
            .filter(|h| *h != sel)
    })
    .await
    .expect("the route moved");
    wait_state(&cl, &f.id, |s| *s == ForwardState::Active).await;
    assert_eq!(get(f.local_port, "/two").await.1, b"hello /two");
    assert_eq!(cl.forwards().len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_forward_through_the_relay() {
    let _serial = serial();
    use yahui_relay::server::TestRelay;
    let w = World::new();
    let src = w.source("R").start();
    let token = yahui_relay::new_token();
    let relay = TestRelay::start(
        "127.0.0.1:0".parse().unwrap(),
        vec![yahui_relay::token_sha256(&token)],
    )
    .await
    .unwrap();
    let bridge = src.bridge();
    let h = testhub::TestHub::start_with(move |cfg| {
        cfg.providers = vec![std::sync::Arc::new(yahui_hub::discovery::LocalProvider {
            label: "R".into(),
            herdr_name: None,
            bridge,
        })];
        cfg.poll_interval = Duration::from_millis(200);
    })
    .await;
    h.listen(true).await;
    let rid = yahui_relay::new_relay_id();
    h.call(
        "hub.set_relay",
        serde_json::json!({"url": relay.url(), "token": token, "relay_id": rid}),
    )
    .await
    .unwrap();
    let deadline = Instant::now() + TIMEOUT;
    while h.call("hub.status", serde_json::json!({})).await.unwrap()["relay"]["state"]
        != "connected"
    {
        assert!(Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let (_, t) = h.start_pairing("control", None).await;
    let inv = yahui_client::pair(&t, "Phone", "iPhone", &testhub::opts())
        .await
        .unwrap();
    // The phone reaches the hub only through the relay.
    let relayed = yahui_client::Invite {
        addresses: vec![],
        ..inv
    };
    let mut o = fast_options();
    o.connect.relay_delay = Duration::from_millis(50);
    let cl = yahui_client::Client::start(vec![relayed], o);
    wait_machines(&cl, &[src.machine_id()]).await;
    assert!(cl.hub_connection(0).unwrap().is_relayed());
    let m = MachineId::from(src.machine_id());
    let http = Http::start().await;
    let echo = Echo::start().await;
    let f = cl.forward_open(&m, http.port, None).await.unwrap();
    assert_eq!(get(f.local_port, "/relayed").await.1, b"hello /relayed");

    let (n0, b0) = {
        let s = relay.seen();
        (s.frames.len(), s.bytes)
    };
    let n = 8 * MB;
    let rate = download(f.local_port, n).await;
    let (n1, b1) = {
        let s = relay.seen();
        (s.frames.len(), s.bytes)
    };
    let msgs_per_mb = (n1 - n0) as f64 / (n / MB) as f64;
    eprintln!(
        "relay: 8 MB download at {rate:.0} MB/s; {} relay messages ({:.1} per MB, ≈ {:.2} Durable Object requests per MB at 20:1), {:.2} relayed bytes per payload byte",
        n1 - n0,
        msgs_per_mb,
        msgs_per_mb / 20.0,
        (b1 - b0) as f64 / n as f64
    );
    let ef = cl.forward_open(&m, echo.port, None).await.unwrap();
    let rtt = echo_rtt(ef.local_port, 100).await;
    eprintln!("relay: echo round trip through the forward {rtt:.0} µs");
}
