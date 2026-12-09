//! Network Debug through a real hub and a fake-backend source
//! (docs/02-gateway/02.04): counters per purpose on every link, Network
//! Debug's own traffic in its own purpose, and idle screen re-reads counted
//! at the Herdr boundary (local, not network) without a byte on the network.

mod common;

use common::*;
use serde_json::json;
use std::time::Duration;
use yahui_client::network::{ClientHub, ClientNetwork};
use yahui_client::Key;
use yahui_protocol::agent::{ChatBinding, PROMPT_SUBMIT};
use yahui_protocol::network::{Flow, LatencyKind, LinkTraffic, Purpose};
use yahui_protocol::MachineId;

fn flow(t: &LinkTraffic, p: Purpose) -> (Flow, Flow) {
    t.purposes
        .iter()
        .find(|x| x.purpose == p)
        .map(|x| (x.r#in, x.out))
        .unwrap_or_default()
}

fn requests(t: &LinkTraffic, p: Purpose) -> u64 {
    t.purposes
        .iter()
        .find(|x| x.purpose == p)
        .and_then(|x| x.requests.as_ref())
        .map_or(0, |r| r.count)
}

/// Bytes of every purpose but `debug`, both directions.
fn work_bytes(t: &LinkTraffic) -> u64 {
    t.purposes
        .iter()
        .filter(|p| p.purpose != Purpose::Debug)
        .map(|p| p.r#in.bytes + p.out.bytes)
        .sum()
}

fn debug_bytes(t: &LinkTraffic) -> u64 {
    let (i, o) = flow(t, Purpose::Debug);
    i.bytes + o.bytes
}

/// Every network link of one report, by name: the client's view of its hub,
/// the hub's view of that client, the hub's side of each machine link and
/// the source's side of the same link.
fn network_links(h: &ClientHub) -> Vec<(String, LinkTraffic)> {
    let hub = h.hub.as_ref().expect("the hub's report");
    let mut v = vec![("client→hub (client)".to_owned(), h.traffic.clone())];
    for c in hub.clients.iter().filter(|c| c.requester) {
        v.push(("client→hub (hub)".into(), c.traffic.clone()));
    }
    for s in &hub.sources {
        v.push((format!("hub→{} (hub)", s.label), s.traffic.clone()));
        let src = s.source.as_ref().expect("the source's report");
        for c in src.connections.iter().filter(|c| c.this_link) {
            v.push((format!("hub→{} (source)", s.label), c.traffic.clone()));
        }
    }
    v
}

async fn report(nd: &yahui_client::network::NetworkDebug) -> ClientNetwork {
    let r = tokio::time::timeout(TIMEOUT, nd.next())
        .await
        .expect("a report")
        .expect("open");
    assert_eq!(r.hubs.len(), 1);
    r
}

/// Waits for a report whose hub part is complete (the source answered).
async fn full_report(nd: &yahui_client::network::NetworkDebug) -> ClientNetwork {
    loop {
        let r = report(nd).await;
        let h = &r.hubs[0];
        if h.hub
            .as_ref()
            .is_some_and(|n| n.sources.iter().all(|s| s.source.is_some()))
        {
            return r;
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_link_counts_per_purpose_and_debug_traffic_stays_apart() {
    let w = World::new();
    let a = w.source("A").start();
    let ha = w.hub("HA", &a, &[]).start();
    let cl = client(vec![ha.device("laptop", "control")]);
    let am = a.machine_id();
    wait_machines(&cl, std::slice::from_ref(&am)).await;
    let mid = MachineId::from(am.as_str());

    // Catalog (watch), management (a command lookup), terminal output and
    // input (a rendered view, typed text).
    wait_catalog(&cl, &am, "catalog", |_| true).await;
    let missing = cl
        .call(
            &mid,
            "command.get",
            json!({"machine_id": am, "command_id": "cmd_nope"}),
        )
        .await;
    assert!(missing.is_err(), "{missing:?}");
    let (mut v, terms) = open_tab(&cl, &am, "lite", "1").await;
    let t = terms[0].clone();
    v.wait_ready(t.as_str(), TIMEOUT).await.unwrap();
    v.type_text(&t, "measured").await.unwrap();
    v.key(&t, &Key::Enter).await.unwrap();
    v.wait_text(Some(t.as_str()), "measured", TIMEOUT)
        .await
        .unwrap();

    let nd = cl.network_debug(Duration::from_millis(250));
    let r = full_report(&nd).await;
    let h = &r.hubs[0];
    assert!(h.connected);
    assert_eq!(h.route, "tls");
    assert!(
        r.coverage.note.contains("not OS network usage"),
        "{:?}",
        r.coverage
    );
    assert!(r.coverage.excluded.iter().any(|e| e.contains("TLS")));

    // The client's view: every purpose it used, with round trips.
    assert_eq!(h.traffic.latency, LatencyKind::RoundTrip);
    for p in [
        Purpose::Catalog,
        Purpose::Management,
        Purpose::TerminalOutput,
        Purpose::TerminalInput,
        Purpose::Debug,
    ] {
        let (i, o) = flow(&h.traffic, p);
        assert!(
            i.bytes > 0 && o.bytes > 0,
            "{p:?} client view: in {i:?} out {o:?}"
        );
        assert!(requests(&h.traffic, p) > 0, "{p:?} has timed requests");
    }
    // Output arrives without asking: many more frames in than out.
    let (ti, to) = flow(&h.traffic, Purpose::TerminalOutput);
    assert!(ti.messages > to.messages, "{ti:?} {to:?}");

    let hub = h.hub.as_ref().unwrap();
    assert_eq!(hub.process.role, "hub");
    let me: Vec<_> = hub.clients.iter().filter(|c| c.requester).collect();
    assert_eq!(me.len(), 1, "{:?}", hub.clients);
    assert_eq!(me[0].route, "tls");
    // The hub's view of this client mirrors the client's (in ↔ out).
    let (hi, ho) = flow(&me[0].traffic, Purpose::TerminalInput);
    let (ci, co) = flow(&h.traffic, Purpose::TerminalInput);
    assert_eq!((hi.messages, ho.messages), (co.messages, ci.messages));

    let s = &hub.sources[0];
    assert_eq!(
        (s.transport.as_str(), s.connection.as_str()),
        ("local", "online")
    );
    assert_eq!(s.machine_id.as_deref(), Some(am.as_str()));
    assert_eq!(s.traffic.latency, LatencyKind::RoundTrip);
    for p in [
        Purpose::Catalog,
        Purpose::Management,
        Purpose::TerminalOutput,
        Purpose::TerminalInput,
        Purpose::Debug,
    ] {
        let (i, o) = flow(&s.traffic, p);
        assert!(
            i.bytes > 0 && o.bytes > 0,
            "{p:?} hub→source: in {i:?} out {o:?}"
        );
    }
    let src = s.source.as_ref().unwrap();
    assert_eq!(src.machine_id, am);
    let link: Vec<_> = src.connections.iter().filter(|c| c.this_link).collect();
    assert_eq!(
        link.len(),
        1,
        "the hub's own connection is marked: {:?}",
        src.connections
    );
    assert_eq!(link[0].traffic.latency, LatencyKind::Handling);
    assert!(requests(&link[0].traffic, Purpose::Catalog) > 0);
    // Herdr: local calls (catalog reads, the view, its output and input).
    assert_eq!(src.herdr.latency, LatencyKind::Call);
    assert!(
        requests(&src.herdr, Purpose::Catalog) > 0,
        "{:?}",
        src.herdr
    );
    assert!(
        flow(&src.herdr, Purpose::TerminalOutput).0.bytes > 0,
        "{:?}",
        src.herdr
    );
    assert!(
        requests(&src.herdr, Purpose::TerminalInput) > 0,
        "{:?}",
        src.herdr
    );
    assert_eq!(
        debug_bytes(&src.herdr),
        0,
        "Network Debug never reaches Herdr"
    );

    // With nothing else happening, only Network Debug's own traffic moves:
    // every other purpose stays exactly where it was on every link.
    drop(v);
    tokio::time::sleep(Duration::from_millis(500)).await;
    let before = network_links(&full_report(&nd).await.hubs[0]);
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let after = network_links(&full_report(&nd).await.hubs[0]);
    assert_eq!(before.len(), 4, "{before:?}");
    for ((name, b), (_, a)) in before.iter().zip(&after) {
        assert_eq!(
            work_bytes(b),
            work_bytes(a),
            "{name}: only debug traffic while idle"
        );
        assert!(
            debug_bytes(a) > debug_bytes(b),
            "{name}: the debug window's own polls are counted as debug"
        );
    }

    // Reset zeroes every viewpoint.
    nd.reset().await.unwrap();
    let r = full_report(&nd).await;
    for (name, l) in network_links(&r.hubs[0]) {
        assert_eq!(work_bytes(&l), 0, "{name} after reset: {l:?}");
    }
    nd.close();
    assert!(nd.next().await.is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_read_device_reads_but_cannot_reset() {
    let w = World::new();
    let a = w.source("A").start();
    let ha = w.hub("HA", &a, &[]).start();
    let cl = client(vec![ha.device("phone", "read")]);
    wait_machines(&cl, &[a.machine_id()]).await;
    let nd = cl.network_debug(Duration::from_millis(250));
    let r = full_report(&nd).await;
    assert_eq!(r.hubs[0].hub.as_ref().unwrap().sources.len(), 1);
    let e = nd.reset().await.unwrap_err();
    assert!(e.contains("read permission"), "{e}");
}

/// The network debug capsule's routed probe (yahui-client `probe`):
/// `source.ping` goes through the hub by `machine_id`, the machine's source
/// answers it, it is `debug` traffic, and the round trip is kept on the
/// machine and on the hub slot it went through.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_machine_answers_source_ping_through_its_hub() {
    let w = World::new();
    let a = w.source("A").start();
    let ha = w.hub("HA", &a, &[]).start();
    let cl = client(vec![ha.device("phone", "read")]);
    let am = a.machine_id();
    wait_machines(&cl, std::slice::from_ref(&am)).await;
    let mid = MachineId::from(am.as_str());
    // The source's own answer (not "method not found").
    let v = cl
        .call(&mid, "source.ping", json!({"machine_id": am}))
        .await
        .expect("the source answers source.ping");
    assert_eq!(v, json!({}));
    let p = cl.ping_machine(&mid).await.expect("routed round trip");
    assert!(p.ms > 0.0 && p.ms < 5000.0, "{p:?}");
    assert_eq!(p.slot, 0);
    let l = cl.net_links();
    let m = l.machines.iter().find(|m| m.machine_id == am).unwrap();
    assert!(
        m.reachable && m.route.as_ref().is_some_and(|r| r.hub == Some(0)),
        "{m:?}"
    );
    assert!(m.rtt.as_ref().is_some_and(|r| (r.ms - p.ms).abs() < 1e-9));
    assert!(l.slots[0].rtt.machine.is_some());
    // Counted as Network Debug's own traffic on the client's link.
    let nd = cl.network_debug(Duration::from_millis(250));
    let r = report(&nd).await;
    assert!(
        requests(&r.hubs[0].traffic, Purpose::Debug) >= 3,
        "{:?}",
        r.hubs[0].traffic
    );
    nd.close();
}

// ---------------------------------------------------------------------
// Idle screen re-reads (the agent service reads an idle agent's input box
// every 2 s while its conversation is watched).

fn codex_idle_screen() -> String {
    "\x1b[0m\n\x1b[1m› \x1b[0m\x1b[2mAsk Codex to do anything\x1b[0m\n\n  GPT-6-Luna low · Context 90% left · proj · main\n".into()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[cfg(target_os = "linux")]
async fn idle_screen_rereads_are_local_and_cost_no_network() {
    let w = World::new();
    let codex = w.root().join("codex");
    let dir = codex.join("sessions/2026/11/26");
    std::fs::create_dir_all(&dir).unwrap();
    let sid = "0199a0a0-0000-7000-8000-0000000c0de9";
    let rollout = dir.join(format!("rollout-2026-11-26T00-00-00-{sid}.jsonl"));
    std::fs::write(&rollout, format!("{}\n", json!({"timestamp": "2026-11-26T00:00:00Z", "type": "session_meta", "payload": {"id": sid, "source": "cli", "cwd": "/w", "cli_version": "0.170.0"}}))).unwrap();
    // A process holding the rollout open for writing, as Codex does.
    let mut agent = std::process::Command::new("sh")
        .args([
            "-c",
            "exec 3>>\"$0\"; exec sleep 300",
            rollout.to_str().unwrap(),
        ])
        .spawn()
        .unwrap();
    let a = w
        .source_env("A", &[("CODEX_HOME", codex.to_str().unwrap())])
        .start();
    let ha = w.hub("HA", &a, &[]).start();
    let cl = client(vec![ha.device("laptop", "control")]);
    let m = MachineId::from(a.machine_id());
    a.call(
        "fake.set_screen",
        json!({"session": "main", "terminal_id": "term-1", "text": codex_idle_screen()}),
    );
    a.call("fake.set_terminal", json!({"session": "main", "terminal_id": "term-1", "agent": "codex", "pid": agent.id(), "status": "done"}));
    let v = wait_catalog(&cl, m.as_str(), "bound", |v| {
        v.state
            .terminals()
            .any(|t| matches!(t.chat_binding, ChatBinding::Bound { .. }))
    })
    .await;
    let t = v
        .state
        .terminals()
        .find(|t| matches!(t.chat_binding, ChatBinding::Bound { .. }))
        .unwrap()
        .clone();
    let ChatBinding::Bound {
        conversation_id, ..
    } = t.chat_binding.clone()
    else {
        unreachable!()
    };
    let cw = cl.watch_agent(&m, &conversation_id, None);
    // The screen was read: sending is offered (the input box is empty).
    let mut ev = cw.subscribe();
    tokio::time::timeout(TIMEOUT, async {
        while !cw
            .state()
            .is_some_and(|s| s.capabilities().allows(PROMPT_SUBMIT))
        {
            let _ = ev.recv().await;
        }
    })
    .await
    .expect("idle capabilities");

    let nd = cl.network_debug(Duration::from_millis(250));
    // Let the watch's start settle, then measure an idle stretch.
    tokio::time::sleep(Duration::from_secs(1)).await;
    let r0 = full_report(&nd).await;
    let screen0 = requests(
        &r0.hubs[0].hub.as_ref().unwrap().sources[0]
            .source
            .as_ref()
            .unwrap()
            .herdr,
        Purpose::Screen,
    );
    let before = network_links(&r0.hubs[0]);
    tokio::time::sleep(Duration::from_millis(4500)).await;
    let r1 = full_report(&nd).await;
    let herdr = &r1.hubs[0].hub.as_ref().unwrap().sources[0]
        .source
        .as_ref()
        .unwrap()
        .herdr;
    let screen1 = requests(herdr, Purpose::Screen);
    let (screen_in, _) = flow(herdr, Purpose::Screen);
    assert!(
        screen1 >= screen0 + 2,
        "idle re-reads every 2 s are counted at the Herdr boundary: {screen0} → {screen1}"
    );
    assert!(screen_in.bytes > 0, "screen text bytes: {herdr:?}");
    let after = network_links(&r1.hubs[0]);
    for ((name, b), (_, a)) in before.iter().zip(&after) {
        assert_eq!(
            work_bytes(b),
            work_bytes(a),
            "{name}: idle screen re-reads put nothing on the network"
        );
    }
    let _ = agent.kill();
}
