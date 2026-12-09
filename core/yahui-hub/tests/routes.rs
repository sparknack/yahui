//! Route selection in the client: routes are
//! sticky, a new one is picked only when the selected one becomes invalid
//! (earliest valid hub in configuration order), and no route is selected
//! before the initial discovery settled (every hub answered once, or the
//! discovery limit passed).

mod common;

use common::*;
use std::time::{Duration, Instant};
use tokio::net::{TcpListener, TcpStream};
use yahui_client::{Client, ClientOptions, Event, Invite, View};
use yahui_protocol::{MachineId, TerminalId};

fn text(v: &View, t: &TerminalId) -> String {
    v.screen(t.as_str()).map(|s| s.text()).unwrap_or_default()
}

/// A TCP relay in front of a hub that holds every accepted connection for
/// `delay` before relaying it: the hub's hello (and so its machine list)
/// reaches the client that much later. Returns the relay's address.
async fn delaying_relay(target: String, delay: Duration) -> String {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap().to_string();
    tokio::spawn(async move {
        loop {
            let Ok((mut down, _)) = l.accept().await else {
                return;
            };
            let target = target.clone();
            tokio::spawn(async move {
                tokio::time::sleep(delay).await;
                let Ok(mut up) = TcpStream::connect(&target).await else {
                    return;
                };
                let _ = tokio::io::copy_bidirectional(&mut down, &mut up).await;
            });
        }
    });
    addr
}

fn via(mut inv: Invite, addr: String) -> Invite {
    inv.addresses = vec![addr];
    inv
}

fn client_with_limit(invites: Vec<Invite>, limit: Duration) -> Client {
    let o = ClientOptions {
        discovery_limit: limit,
        ..fast_options()
    };
    Client::start(invites, o)
}

/// Every hub `RouteChanged` reported for `m`, in order.
fn route_log(
    rx: &mut tokio::sync::broadcast::Receiver<Event>,
    m: &MachineId,
) -> Vec<Option<usize>> {
    let mut v = Vec::new();
    while let Ok(e) = rx.try_recv() {
        if let Event::RouteChanged { machine, hub } = e {
            if &machine == m {
                v.push(hub);
            }
        }
    }
    v
}

async fn type_and_see(v: &mut View, t: &TerminalId, s: &str) {
    v.type_text(t, &format!("{s}\r")).await.unwrap();
    v.wait_text(Some(t.as_str()), s, TIMEOUT)
        .await
        .unwrap_or_else(|e| panic!("{s} not seen: {e}"));
}

/// (d) All hubs answer: settled as soon as both lists are in, without
/// waiting for the limit; D starts on the first hub and never moves.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn discovery_settles_when_every_hub_answered_and_starts_on_the_first_hub() {
    let w = World::new();
    let a = w.source("A").start();
    let c = w.source("C").start();
    let d = w.source("D").start();
    let ha = w.hub("HA", &a, &[&d]).start();
    let hc = w.hub("HC", &c, &[&d]).start();
    wait_hub_online(&ha, &[a.machine_id(), d.machine_id()]).await;
    // HA answers 600 ms later than HC.
    let ra = delaying_relay(ha.addr(), Duration::from_millis(600)).await;
    let limit = Duration::from_secs(10);
    let t0 = Instant::now();
    let cl = client_with_limit(
        vec![
            via(ha.device("phone", "read"), ra),
            hc.device("phone", "read"),
        ],
        limit,
    );
    let mut rx = cl.subscribe();
    let dm = MachineId::from(d.machine_id());
    // HC's list alone does not settle the discovery, and selects nothing.
    cl.wait_for(TIMEOUT, |c| c.machine(&dm).filter(|m| !m.routes.is_empty()))
        .await
        .expect("D listed");
    if !cl.discovery_settled() {
        assert_eq!(cl.machine(&dm).unwrap().selected_hub, None);
    }
    tokio::time::timeout(TIMEOUT, cl.wait_discovery())
        .await
        .expect("settled");
    let took = t0.elapsed();
    assert!(
        took < Duration::from_secs(4),
        "settled after {took:?}: must not wait for the {limit:?} limit"
    );
    assert!(
        took >= Duration::from_millis(600),
        "settled before HA answered: {took:?}"
    );
    assert_eq!(cl.machine(&dm).unwrap().selected_hub, Some(0));
    wait_catalog(&cl, dm.as_str(), "D via HA", |v| v.hub == 0).await;
    assert_eq!(
        route_log(&mut rx, &dm),
        vec![Some(0)],
        "one selection, no move"
    );
}

/// (d) One hub unreachable (nothing listens): the discovery settles after
/// its connect failure, not after the limit.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn discovery_settles_after_an_unreachable_hubs_connect_failure() {
    let w = World::new();
    let a = w.source("A").start();
    let c = w.source("C").start();
    let d = w.source("D").start();
    let mut ha = w.hub("HA", &a, &[&d]).start();
    let hc = w.hub("HC", &c, &[&d]).start();
    let ia = ha.device("phone", "read");
    ha.kill();
    // HC's first list must already name D online for D to be routed at once.
    wait_hub_online(&hc, &[c.machine_id(), d.machine_id()]).await;
    let limit = Duration::from_secs(10);
    let t0 = Instant::now();
    let cl = client_with_limit(vec![ia, hc.device("phone", "read")], limit);
    tokio::time::timeout(TIMEOUT, cl.wait_discovery())
        .await
        .expect("settled");
    let took = t0.elapsed();
    assert!(took < Duration::from_secs(4), "settled after {took:?}");
    assert!(cl.hub_error(0).is_some(), "HA's connect failed");
    let dm = MachineId::from(d.machine_id());
    assert_eq!(cl.machine(&dm).unwrap().selected_hub, Some(1));
}

/// (a) HC's list arrives first and HA's only after the discovery limit:
/// D is routed through HC, and when HA's list arrives the route stays on
/// HC and an open view survives.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_later_preferred_hub_does_not_move_the_route_or_end_views() {
    let w = World::new();
    let a = w.source("A").start();
    let c = w.source("C").start();
    let d = w.source("D").start();
    let ha = w.hub("HA", &a, &[&d]).start();
    let hc = w.hub("HC", &c, &[&d]).start();
    wait_hub_online(&ha, &[a.machine_id(), d.machine_id()]).await;
    wait_hub_online(&hc, &[c.machine_id(), d.machine_id()]).await;
    // HA answers 1.5 s late (within the 3 s connect timeout), well after
    // the 300 ms discovery limit.
    let ra = delaying_relay(ha.addr(), Duration::from_millis(1500)).await;
    let cl = client_with_limit(
        vec![
            via(ha.device("phone", "control"), ra),
            hc.device("phone", "control"),
        ],
        Duration::from_millis(300),
    );
    let mut rx = cl.subscribe();
    let dm = d.machine_id();
    let mid = MachineId::from(dm.as_str());
    tokio::time::timeout(TIMEOUT, cl.wait_discovery())
        .await
        .expect("settled by the limit");
    assert!(cl.hub_connection(0).is_none(), "HA has not answered yet");
    wait_catalog(&cl, &dm, "D via HC", |v| v.hub == 1).await;
    let (mut v, terms) = open_tab(&cl, &dm, "main", "run").await;
    assert_eq!(v.hub(), 1);
    let t = terms[0].clone();
    v.wait_ready(t.as_str(), TIMEOUT).await.unwrap();
    type_and_see(&mut v, &t, "before-ha").await;

    // HA's list arrives: D is listed through both hubs, still routed via HC.
    cl.wait_for(TIMEOUT, |c| {
        c.machine(&mid)
            .filter(|m| m.routes.iter().filter(|r| r.hub_online).count() == 2)
    })
    .await
    .expect("D listed by HA too");
    // Give a (wrong) move every chance to happen.
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(cl.machine(&mid).unwrap().selected_hub, Some(1));
    type_and_see(&mut v, &t, "after-ha").await;
    assert!(v.closed().is_none(), "the view survives HA's arrival");
    assert_eq!(fake_views(&d).len(), 1);
    let cat = cl.catalog(&mid).unwrap();
    assert!(cat.hub == 1 && !cat.stale);
    assert_eq!(route_log(&mut rx, &mid), vec![Some(1)], "no move to HA");
    assert!(text(&v, &t).contains("after-ha"));
}

/// (b) The selected hub loses the machine while it stays connected: the
/// route moves, and the open view reopens itself through the other hub
/// (the protocol view on HA ends with `runtime_offline` or `route_changed`;
/// the caller's view goes on, nothing typed is replayed).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn losing_the_machine_on_the_selected_hub_moves_the_route() {
    let w = World::new();
    let a = w.source("A").start();
    let c = w.source("C").start();
    let d = w.source("D").start();
    let mut ha = w.hub("HA", &a, &[&d]);
    // HA's bridge to D: refuses while `cut` exists and records its pid, so
    // that only HA's link to D can be dropped.
    let cut = w.root().join("ha-cut-d");
    let pidf = w.root().join("ha-d-bridge.pid");
    let inner: Vec<String> = d.bridge().iter().map(|s| sh_q(s)).collect();
    let wrapped = serde_json::json!({"machines": [{"label": "D", "bridge_command": [
        "sh", "-c",
        format!("if [ -e {cut} ]; then echo 'cut' >&2; exit 1; fi; echo $$ > {pidf}; exec {inner}",
            cut = sh_q(cut.to_str().unwrap()), pidf = sh_q(pidf.to_str().unwrap()), inner = inner.join(" "))
    ]}]});
    std::fs::write(&ha.config, wrapped.to_string()).unwrap();
    ha.spawn();
    let hc = w.hub("HC", &c, &[&d]).start();
    wait_hub_online(&ha, &[a.machine_id(), d.machine_id()]).await;
    let cl = client(vec![
        ha.device("phone", "control"),
        hc.device("phone", "control"),
    ]);
    wait_machines(&cl, &[a.machine_id(), c.machine_id(), d.machine_id()]).await;
    let dm = d.machine_id();
    let mid = MachineId::from(dm.as_str());
    wait_catalog(&cl, &dm, "D via HA", |v| v.hub == 0).await;
    let (mut v, terms) = open_tab(&cl, &dm, "main", "run").await;
    assert_eq!(v.hub(), 0);
    let t = terms[0].clone();
    v.wait_ready(t.as_str(), TIMEOUT).await.unwrap();
    type_and_see(&mut v, &t, "via-ha").await;

    std::fs::write(&cut, b"").unwrap();
    let pid: i32 = std::fs::read_to_string(&pidf)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    // SAFETY: a process of this test.
    unsafe { libc::kill(pid, libc::SIGKILL) };
    // HA's link to D dropped: HA itself ends the protocol view
    // (`runtime_offline`), unless the client's route move (`route_changed`)
    // comes first; either way the library reopens it on HC.
    let reason = wait_reopened(&mut v, 0).await;
    assert!(
        reason == "runtime_offline" || reason == "route_changed",
        "{reason}"
    );
    assert_eq!(v.hub(), 1, "reopened through HC");
    assert!(v.closed().is_none());
    assert_eq!(cl.machine(&mid).unwrap().selected_hub, Some(1));
    assert!(cl.hub_connection(0).is_some(), "HA itself stays connected");
    wait_fake_views(&d, 1);
    type_and_see(&mut v, &t, "via-hc").await;
    assert_eq!(
        text(&v, &t).matches("via-ha").count(),
        1,
        "nothing replayed"
    );
    let (v2, t2) = (&mut v, t.clone());

    // HA reaches D again: no move back, the view on HC goes on.
    std::fs::remove_file(&cut).unwrap();
    cl.wait_for(TIMEOUT, |c| {
        c.machine(&mid).filter(|m| {
            m.routes
                .iter()
                .any(|r| r.hub == 0 && r.connection.as_str() == "online")
        })
    })
    .await
    .expect("HA lists D online again");
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(cl.machine(&mid).unwrap().selected_hub, Some(1));
    type_and_see(v2, &t2, "still-hc").await;
    assert_eq!(v2.recoveries().count, 1, "no second reopen");
}

fn sh_q(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}
