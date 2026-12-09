//! The network debug capsule's numbers (yahui-client `probe`, docs
//! 02-gateway/02.04 "Wire bytes and probes"): bytes on the wire per hub
//! slot, `hub.ping`, the relay leg's ping through the test relay, route
//! changes, and nothing at all while nobody asks.

#[path = "support/testhub.rs"]
mod testhub;

use serde_json::json;
use std::time::Duration;
use testhub::*;
use yahui_client::conn::ConnectOptions;
use yahui_client::probe::{NetEventKind, ProbeError};
use yahui_client::{pair, Client, ClientOptions, Invite};
use yahui_relay::server::TestRelay;

fn client_opts() -> ClientOptions {
    let mut o = ClientOptions::default();
    o.connect = ConnectOptions {
        timeout: Duration::from_secs(5),
        stagger: Duration::from_millis(100),
        relay_delay: Duration::from_millis(100),
        ..ConnectOptions::default()
    };
    o
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_direct_hub_counts_its_wire_bytes_and_answers_hub_ping() {
    let h = TestHub::start().await;
    h.listen(true).await;
    let (_, t) = h.start_pairing("read", None).await;
    let inv = pair(&t, "Phone", "iPhone", &opts()).await.unwrap();
    let cl = Client::start(vec![inv], client_opts());
    cl.wait_for(T, |c| c.hub_connection(0).map(|_| ()))
        .await
        .expect("connected");

    let l = cl.net_links();
    let s = &l.slots[0];
    assert!(s.connected);
    assert_eq!(s.route.as_deref(), Some("tls"));
    assert!(
        s.address
            .as_deref()
            .is_some_and(|a| a.starts_with("127.0.0.1:")),
        "{s:?}"
    );
    assert!(!s.machine_hub);
    // TLS records both ways (the handshake alone is more than a kilobyte),
    // the slot's total at least the connection's.
    assert!(s.wire.rx > 1000 && s.wire.tx > 500, "{s:?}");
    assert!(s.wire_total.rx >= s.wire.rx && s.wire_total.tx >= s.wire.tx);
    assert!(s.rtt.hub.is_none(), "no probe yet");
    // The first connection is a link event (from nothing).
    let ev = cl.net_events(0);
    assert_eq!(ev.len(), 1, "{ev:?}");
    assert_eq!(
        (
            ev[0].kind,
            ev[0].from.is_none(),
            ev[0].to.as_ref().map(|r| r.kind.as_str())
        ),
        (NetEventKind::Link, true, Some("tls"))
    );
    assert_eq!(l.last_event, ev[0].seq);

    // Nobody asks: once the connection's own set-up is done (hello, the
    // machine list, addresses), nothing moves (no timer, no probe).
    let mut before = cl.net_links().slots[0].wire_total;
    loop {
        tokio::time::sleep(Duration::from_millis(300)).await;
        let now = cl.net_links().slots[0].wire_total;
        if now == before {
            break;
        }
        before = now;
    }
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(
        cl.net_links().slots[0].wire_total,
        before,
        "no traffic while unasked"
    );

    // `hub.ping`: a round trip, kept on the slot; its bytes are counted.
    let p = cl.ping_hub(0).await.expect("hub.ping");
    assert!(p.ms > 0.0 && p.ms < 5000.0, "{p:?}");
    assert_eq!((p.slot, p.route.as_str()), (0, "tls"));
    let after = cl.net_links().slots[0].clone();
    assert!(after
        .rtt
        .hub
        .as_ref()
        .is_some_and(|r| (r.ms - p.ms).abs() < 1e-9));
    assert!(after.wire_total.tx > before.tx && after.wire_total.rx > before.rx);
    // Not a relay route; no machine on this hub.
    assert!(matches!(
        cl.ping_relay(0).await,
        Err(ProbeError::NotRelayed)
    ));
    assert!(matches!(
        cl.ping_machine(&yahui_protocol::MachineId::from("m_nope"))
            .await,
        Err(ProbeError::NotConnected)
    ));

    // The connection drops and comes back: a link event with the gap; the
    // new connection's counter starts again, the slot's keeps counting.
    let total = after.wire_total;
    cl.hub_connection(0).unwrap().close();
    let ev = cl
        .wait_for(T, |c| Some(c.net_events(1)).filter(|e| !e.is_empty()))
        .await
        .expect("reconnected");
    assert_eq!(ev[0].kind, NetEventKind::Link);
    assert!(
        ev[0].from.is_some() && ev[0].unreachable_ms.is_some(),
        "{ev:?}"
    );
    let s = cl.net_links().slots[0].clone();
    assert!(
        s.wire_total.rx > total.rx && s.wire.rx < s.wire_total.rx,
        "{s:?}"
    );
    cl.shutdown();
    let _ = h.call("hub.ping", json!({})).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn through_the_test_relay_the_relay_leg_and_the_hub_answer() {
    let token = yahui_relay::new_token();
    let relay = TestRelay::start(
        "127.0.0.1:0".parse().unwrap(),
        vec![yahui_relay::token_sha256(&token)],
    )
    .await
    .unwrap();
    let h = TestHub::start().await;
    h.listen(true).await;
    // The hub on the relay; the device paired directly keeps its relay.
    let id = yahui_relay::new_relay_id();
    h.call(
        "hub.set_relay",
        json!({"url": relay.url(), "token": token, "relay_id": id}),
    )
    .await
    .unwrap();
    let deadline = tokio::time::Instant::now() + T;
    while h.call("hub.status", json!({})).await.unwrap()["relay"]["state"] != "connected" {
        assert!(tokio::time::Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let (_, t) = h.start_pairing("read", None).await;
    let inv = pair(&t, "Phone", "iPhone", &opts()).await.unwrap();
    assert!(inv.relay.is_some());
    // Only the relay reaches it.
    let relayed = Invite {
        addresses: vec![],
        ..inv
    };
    let cl = Client::start(vec![relayed], client_opts());
    cl.wait_for(T, |c| c.hub_connection(0).map(|_| ()))
        .await
        .expect("connected through the relay");

    let s = cl.net_links().slots[0].clone();
    assert_eq!(s.route.as_deref(), Some("relay"));
    assert!(s
        .address
        .as_deref()
        .is_some_and(|a| a.starts_with("relay:")));
    // The relayed stream's bytes (the inner TLS records).
    assert!(s.wire.rx > 1000 && s.wire.tx > 500, "{s:?}");

    // The app ↔ relay leg: one WebSocket ping, answered by the relay.
    let leg = cl.ping_relay(0).await.expect("the relay answers");
    assert!(leg.ms > 0.0 && leg.ms < 5000.0);
    assert_eq!(leg.route, "relay");
    // The app ↔ hub round trip goes through the relay too.
    let hub = cl.ping_hub(0).await.expect("hub.ping through the relay");
    assert!(hub.ms > 0.0);
    let r = cl.net_links().slots[0].rtt.clone();
    assert!(r.relay.is_some() && r.hub.is_some(), "{r:?}");
    cl.shutdown();
}
