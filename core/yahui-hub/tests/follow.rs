//! Commands that outlive their submission: the client library follows them
//! and emits `Event::CommandResolved` once, driven by the
//! `command.updated` push, or by `command.get` when the push cannot arrive
//! (the route moved to another hub). Every followed command ends in exactly
//! one outcome: `CommandResolved` (its final record) or
//! `CommandUnconfirmed` (the library gave up: the source lost it, the
//! follow limit passed, the machine was removed, the client stopped).

mod common;

use common::*;
use serde_json::json;
use std::time::Duration;
use tokio::sync::broadcast;
use yahui_client::{Client, ClientOptions, Event, SubmitError, Unconfirmed};
use yahui_protocol::command::{Command, ManagementCommand, TabRename};
use yahui_protocol::MachineId;

async fn resolved(
    rx: &mut broadcast::Receiver<Event>,
    id: &yahui_protocol::CommandId,
    within: Duration,
) -> (MachineId, Command) {
    tokio::time::timeout(within, async {
        loop {
            match rx.recv().await {
                Ok(Event::CommandResolved { machine, command }) if &command.id == id => {
                    return (machine, *command)
                }
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(e) => panic!("events ended: {e}"),
            }
        }
    })
    .await
    .expect("CommandResolved in time")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_command_still_running_when_submit_returns_resolves_by_push() {
    let w = World::new();
    let a = w.source("A").start();
    let ha = w.hub("HA", &a, &[]).start();
    wait_hub_online(&ha, &[a.machine_id()]).await;
    let cl = client(vec![ha.device("phone", "control")]);
    wait_machines(&cl, &[a.machine_id()]).await;
    let am = MachineId::from(a.machine_id());
    let v = wait_catalog(&cl, am.as_str(), "A", |_| true).await;
    let rt = v.state.runtimes().find(|r| r.session_name == "main").unwrap().clone();
    let tab = tab_of(&v.state, &rt);

    a.call("fake.hold", json!({"kind": "tab.rename"}));
    let mut rx = cl.subscribe();
    let r = cl
        .submit(
            &am,
            &rt.id,
            ManagementCommand::TabRename(TabRename {
                tab_id: tab.id.clone(),
                label: "later".into(),
            }),
            Duration::from_millis(300),
        )
        .await;
    let (id, last) = match r {
        Err(SubmitError::Timeout { id, last }) => (id, last),
        other => panic!("expected a timeout: {other:?}"),
    };
    // The pending record already names its target.
    let last = last.expect("a record was seen");
    assert_eq!(last.target.tab_id.as_ref(), Some(&tab.id));
    assert_eq!(cl.followed_commands(), vec![id.clone()]);
    a.call("fake.release", json!({}));
    // The push resolves it well before the first command.get (5 s).
    let (m, rec) = resolved(&mut rx, &id, Duration::from_secs(4)).await;
    assert_eq!(m, am);
    assert_eq!(rec.state.as_str(), "submitted");
    assert_eq!(rec.kind, "tab.rename");
    assert_eq!(rec.target.tab_id.as_ref(), Some(&tab.id));
    assert_eq!(rec.target.runtime_id.as_ref(), Some(&rt.id));
    assert!(cl.followed_commands().is_empty());
    // Once only.
    assert!(
        tokio::time::timeout(Duration::from_millis(500), async {
            loop {
                if let Ok(Event::CommandResolved { .. }) = rx.recv().await {
                    return;
                }
            }
        })
        .await
        .is_err()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_followed_command_resolves_through_another_hub_when_its_route_moves() {
    let w = World::new();
    let a = w.source("A").start();
    let c = w.source("C").start();
    let d = w.source("D").start();
    let mut ha = w.hub("HA", &a, &[&d]).start();
    let hc = w.hub("HC", &c, &[&d]).start();
    wait_hub_online(&ha, &[a.machine_id(), d.machine_id()]).await;
    let cl = client(vec![
        ha.device("phone", "control"),
        hc.device("phone", "control"),
    ]);
    wait_machines(&cl, &[a.machine_id(), c.machine_id(), d.machine_id()]).await;
    let dm = MachineId::from(d.machine_id());
    let v = wait_catalog(&cl, dm.as_str(), "D via HA", |v| v.hub == 0).await;
    let rt = v.state.runtimes().find(|r| r.session_name == "main").unwrap().clone();
    let tab = tab_of(&v.state, &rt);

    d.call("fake.hold", json!({"kind": "tab.rename"}));
    let mut rx = cl.subscribe();
    let r = cl
        .submit(
            &dm,
            &rt.id,
            ManagementCommand::TabRename(TabRename {
                tab_id: tab.id.clone(),
                label: "moved".into(),
            }),
            Duration::from_millis(300),
        )
        .await;
    let Err(SubmitError::Timeout { id, .. }) = r else {
        panic!("expected a timeout: {r:?}")
    };
    // The hub it went through goes away: its push can no longer arrive.
    ha.kill();
    wait_catalog(&cl, dm.as_str(), "D via HC", |v| v.hub == 1).await;
    d.call("fake.release", json!({}));
    // The route change makes the library ask; at the latest the 5 s step does.
    let (m, rec) = resolved(&mut rx, &id, Duration::from_secs(20)).await;
    assert_eq!(m, dm);
    assert_eq!(rec.state.as_str(), "submitted", "{rec:?}");
    let log = d.call("fake.exec_log", json!({}));
    assert_eq!(log.as_array().unwrap().len(), 1, "executed once: {log}");
}

/// The one outcome of a followed command: its final record or why it ended
/// unconfirmed.
#[derive(Debug)]
enum Ended {
    Resolved(Command),
    Unconfirmed(Unconfirmed),
}

async fn ended(
    rx: &mut broadcast::Receiver<Event>,
    id: &yahui_protocol::CommandId,
    within: Duration,
) -> Ended {
    tokio::time::timeout(within, async {
        loop {
            match rx.recv().await {
                Ok(Event::CommandResolved { command, .. }) if &command.id == id => {
                    return Ended::Resolved(*command)
                }
                Ok(Event::CommandUnconfirmed { id: i, reason, .. }) if &i == id => {
                    return Ended::Unconfirmed(reason)
                }
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(e) => panic!("events ended: {e}"),
            }
        }
    })
    .await
    .expect("an outcome in time")
}

/// No second outcome for `id` for a while.
async fn no_second_outcome(rx: &mut broadcast::Receiver<Event>, id: &yahui_protocol::CommandId) {
    let second = tokio::time::timeout(Duration::from_millis(800), async {
        loop {
            match rx.recv().await {
                Ok(Event::CommandResolved { command, .. }) if &command.id == id => return,
                Ok(Event::CommandUnconfirmed { id: i, .. }) if &i == id => return,
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(_) => std::future::pending::<()>().await,
            }
        }
    })
    .await;
    assert!(second.is_err(), "a second outcome for {id}");
}

/// One machine, one hub, a client that checks followed commands every
/// `step` for at most `limit`; the machine's main runtime and one tab.
struct One {
    _w: World,
    a: Src,
    _ha: HubProc,
    cl: Client,
    am: MachineId,
    rt: yahui_protocol::catalog::Runtime,
    tab: yahui_protocol::catalog::Tab,
}

async fn one(step: Duration, limit: Duration) -> One {
    let w = World::new();
    let a = w.source("A").start();
    let ha = w.hub("HA", &a, &[]).start();
    wait_hub_online(&ha, &[a.machine_id()]).await;
    let cl = Client::start(
        vec![ha.device("phone", "control")],
        ClientOptions {
            follow_steps: vec![step],
            follow_limit: limit,
            ..fast_options()
        },
    );
    wait_machines(&cl, &[a.machine_id()]).await;
    let am = MachineId::from(a.machine_id());
    let v = wait_catalog(&cl, am.as_str(), "A", |_| true).await;
    let rt = v
        .state
        .runtimes()
        .find(|r| r.session_name == "main")
        .unwrap()
        .clone();
    let tab = tab_of(&v.state, &rt);
    One {
        _w: w,
        a,
        _ha: ha,
        cl,
        am,
        rt,
        tab,
    }
}

/// Submits a held `tab.rename` that times out: the library follows it.
async fn held_rename(o: &One) -> yahui_protocol::CommandId {
    o.a.call("fake.hold", json!({"kind": "tab.rename"}));
    let r =
        o.cl.submit(
            &o.am,
            &o.rt.id,
            ManagementCommand::TabRename(TabRename {
                tab_id: o.tab.id.clone(),
                label: "held".into(),
            }),
            Duration::from_millis(300),
        )
        .await;
    let Err(SubmitError::Timeout { id, .. }) = r else {
        panic!("expected a timeout: {r:?}")
    };
    assert_eq!(o.cl.followed_commands(), vec![id.clone()]);
    id
}

/// Seen in 0.0.6: a command the source does not know (three
/// `command_not_found` in a row) used to be dropped silently, and its pane
/// waited forever. It now ends unconfirmed, once, is no longer pending,
/// and the catalog is re-read.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn three_misses_end_the_command_unconfirmed_and_reread_the_catalog() {
    let o = one(Duration::from_millis(200), Duration::from_secs(60)).await;
    let mut rx = o.cl.subscribe();
    let id = yahui_client::new_command_id();
    o.cl.follow_command(&o.am, &id);
    assert_eq!(o.cl.followed_commands(), vec![id.clone()]);
    let got = ended(&mut rx, &id, Duration::from_secs(10)).await;
    assert!(
        matches!(got, Ended::Unconfirmed(Unconfirmed::SourceLost)),
        "{got:?}"
    );
    assert!(o.cl.followed_commands().is_empty(), "no longer pending");
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Ok(Event::CatalogResync { machine, .. }) = rx.recv().await {
                if machine == o.am {
                    return;
                }
            }
        }
    })
    .await
    .expect("a catalog resync");
    wait_catalog(&o.cl, o.am.as_str(), "A again", |_| true).await;
    no_second_outcome(&mut rx, &id).await;
}

/// The source restarts without the command (its journal is gone): once it
/// is reachable again the client asks, is told it is not found, and ends
/// the command unconfirmed.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_reconnect_after_the_source_lost_the_command_ends_it_unconfirmed() {
    let mut o = one(Duration::from_millis(300), Duration::from_secs(60)).await;
    let id = held_rename(&o).await;
    let mut rx = o.cl.subscribe();
    o.a.kill();
    for e in std::fs::read_dir(o.a.state.join("journal")).unwrap() {
        std::fs::remove_file(e.unwrap().path()).unwrap();
    }
    o.a.restart();
    let got = ended(&mut rx, &id, Duration::from_secs(20)).await;
    assert!(
        matches!(got, Ended::Unconfirmed(Unconfirmed::SourceLost)),
        "{got:?}"
    );
    assert!(o.cl.followed_commands().is_empty());
    no_second_outcome(&mut rx, &id).await;
}

/// The backstop: a command that never becomes final (held forever, the
/// source keeps answering "dispatching") ends unconfirmed when the follow
/// limit passes.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_command_that_never_ends_is_unconfirmed_at_the_follow_limit() {
    let o = one(Duration::from_millis(200), Duration::from_secs(2)).await;
    let mut rx = o.cl.subscribe();
    let id = held_rename(&o).await;
    let t0 = std::time::Instant::now();
    let got = ended(&mut rx, &id, Duration::from_secs(10)).await;
    assert!(
        matches!(got, Ended::Unconfirmed(Unconfirmed::LimitPassed)),
        "{got:?}"
    );
    assert!(t0.elapsed() < Duration::from_secs(3), "{:?}", t0.elapsed());
    assert!(o.cl.followed_commands().is_empty());
    no_second_outcome(&mut rx, &id).await;
    o.a.call("fake.release", json!({}));
}

/// Confirmed and failed are unchanged: a held command released resolves
/// `submitted`; a failed record resolves `failed`; each once.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn confirmed_and_failed_outcomes_are_unchanged() {
    let o = one(Duration::from_millis(200), Duration::from_secs(60)).await;
    let mut rx = o.cl.subscribe();
    let id = held_rename(&o).await;
    o.a.call("fake.release", json!({}));
    let got = ended(&mut rx, &id, Duration::from_secs(10)).await;
    let Ended::Resolved(rec) = got else {
        panic!("{got:?}")
    };
    assert_eq!(rec.state.as_str(), "submitted");
    no_second_outcome(&mut rx, &id).await;

    // A command the source recorded as failed (its tab does not exist).
    let r =
        o.cl.submit(
            &o.am,
            &o.rt.id,
            ManagementCommand::TabRename(TabRename {
                tab_id: yahui_protocol::TabId::from("t_missing"),
                label: "x".into(),
            }),
            Duration::from_secs(5),
        )
        .await;
    let failed = match r {
        Ok(o) => o.command,
        other => panic!("expected a failed record: {other:?}"),
    };
    assert_eq!(failed.state.as_str(), "failed", "{failed:?}");
    o.cl.follow_command(&o.am, &failed.id);
    let got = ended(&mut rx, &failed.id, Duration::from_secs(10)).await;
    let Ended::Resolved(rec) = got else {
        panic!("{got:?}")
    };
    assert_eq!(rec.state.as_str(), "failed");
    assert!(o.cl.followed_commands().is_empty());
    no_second_outcome(&mut rx, &failed.id).await;
}

/// Removing the machine or shutting the client down ends what is followed
/// too, never silently.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn removal_and_shutdown_end_followed_commands() {
    let o = one(Duration::from_secs(30), Duration::from_secs(60)).await;
    let mut rx = o.cl.subscribe();
    let id = yahui_client::new_command_id();
    o.cl.follow_command(&o.am, &id);
    o.cl.forget_machine(&o.am);
    let got = ended(&mut rx, &id, Duration::from_secs(5)).await;
    assert!(
        matches!(got, Ended::Unconfirmed(Unconfirmed::MachineRemoved)),
        "{got:?}"
    );

    let id = yahui_client::new_command_id();
    o.cl.follow_command(&o.am, &id);
    o.cl.shutdown();
    let got = ended(&mut rx, &id, Duration::from_secs(5)).await;
    assert!(
        matches!(got, Ended::Unconfirmed(Unconfirmed::ClientStopped)),
        "{got:?}"
    );
    assert!(o.cl.followed_commands().is_empty());
    // Followed after the shutdown: ends at once.
    let id = yahui_client::new_command_id();
    o.cl.follow_command(&o.am, &id);
    let got = ended(&mut rx, &id, Duration::from_secs(1)).await;
    assert!(
        matches!(got, Ended::Unconfirmed(Unconfirmed::ClientStopped)),
        "{got:?}"
    );
}
