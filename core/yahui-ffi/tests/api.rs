//! The exported API driven the way Swift drives it: objects from the
//! constructors, async methods awaited from a foreign executor (this test's
//! own tokio runtime stands in for Swift's; the FFI objects run their work
//! on their own runtime), plain records out. Real hubs and fake sources from
//! the hub tests' harness.

#[path = "../../yahui-hub/tests/common/mod.rs"]
mod common;

use common::{fake_views, wait_fake_views, wait_hub_online, World, TIMEOUT};
use serde_json::json;
use std::sync::Arc;
use std::time::{Duration, Instant};
use yahui_ffi::*;

fn config() -> ClientConfig {
    ClientConfig {
        connect_timeout_ms: 3000,
        ..ClientConfig::default()
    }
}

/// Polls `f` every 20 ms until it returns `Some`.
async fn until<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Takes view events until one satisfies `f`; returns every event taken.
async fn view_until(
    v: &Arc<TerminalView>,
    what: &str,
    mut f: impl FnMut(&ViewEvent) -> bool,
) -> Vec<ViewEvent> {
    let deadline = Instant::now() + TIMEOUT;
    let mut all = Vec::new();
    loop {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {what}: {all:?}"
        );
        let batch = v
            .clone()
            .next_events_timeout(200)
            .await
            .unwrap_or_else(|| panic!("view ended while waiting for {what}: {all:?}"));
        for e in batch {
            let hit = f(&e);
            all.push(e);
            if hit {
                return all;
            }
        }
    }
}

fn output_text(events: &[ViewEvent], terminal: &str) -> String {
    let mut s = Vec::new();
    for e in events {
        if let ViewEvent::Output {
            terminal_id, data, ..
        } = e
        {
            if terminal_id == terminal {
                s.extend_from_slice(data);
            }
        }
    }
    String::from_utf8_lossy(&s).into_owned()
}

/// The tab of runtime `session` labeled `label`, and its terminals in layout order.
fn tab(cat: &Catalog, session: &str, label: &str) -> (Tab, Vec<String>) {
    let rt = cat
        .runtimes
        .iter()
        .find(|r| r.session_name == session)
        .unwrap_or_else(|| panic!("no runtime {session}"));
    let t = cat
        .tabs
        .iter()
        .find(|t| t.runtime_id == rt.id && t.label == label)
        .unwrap_or_else(|| panic!("no tab {label} in {session}"))
        .clone();
    let terms = t
        .pane_ids
        .iter()
        .filter_map(|p| match &cat.panes.iter().find(|x| &x.id == p)?.content {
            PaneContent::Terminal { terminal_id } => Some(terminal_id.clone()),
            _ => None,
        })
        .collect();
    (t, terms)
}

async fn catalog_change(ev: &Arc<CatalogEvents>, machine: &str) -> CatalogChange {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let batch = tokio::time::timeout(left, ev.clone().next())
            .await
            .expect("a catalog change in time")
            .expect("stream open");
        if let Some(c) = batch.into_iter().find(|c| c.machine_id == machine) {
            return c;
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn discovery_catalog_commands_and_views() {
    let w = World::new();
    let a = w.source("A").start();
    let b = w.source("B").start();
    let ha = w.hub("HA", &a, &[&b]).start();
    let (am, bm) = (a.machine_id(), b.machine_id());
    wait_hub_online(&ha, &[am.clone(), bm.clone()]).await;

    // Lifecycle: from the invite text, as printed by the hub.
    let invite = serde_json::to_string(&ha.device("phone", "control")).unwrap();
    assert_eq!(
        parse_invites(invite.clone()).unwrap()[0].permission,
        "control"
    );
    let c = YahuiClient::new(invite, config()).unwrap();
    let events = c.events();
    let cats = c.catalog_events();
    c.wait_discovery().await.unwrap();
    assert!(c.discovery_settled());
    let hubs = c.hubs();
    assert_eq!(hubs.len(), 1);
    assert!(hubs[0].connected, "{hubs:?}");

    // Machines: both, reachable through hub 0, catalog protocol negotiated.
    let ms = until("both machines reachable", || {
        let ms = c.machines();
        (ms.len() == 2 && ms.iter().all(|m| m.reachable)).then_some(ms)
    })
    .await;
    for m in &ms {
        assert_eq!(m.selected_hub, Some(0), "{m:?}");
        assert_eq!(m.link, Some(LinkState::Online), "{m:?}");
        assert!(!m.needs_upgrade, "{m:?}");
        assert!(m.protocols.iter().any(|p| p.name == "catalog"), "{m:?}");
        assert_eq!(m.routes.len(), 1);
    }
    assert_eq!(c.resolve_machine("B".into()).as_deref(), Some(bm.as_str()));
    assert_eq!(c.machine(am.clone()).unwrap().label, "A");
    // The global channel saw the discovery.
    let mut seen = Vec::new();
    while let Ok(Some(e)) =
        tokio::time::timeout(Duration::from_millis(300), events.clone().next()).await
    {
        seen.push(e);
    }
    assert!(seen.contains(&ClientEvent::DiscoverySettled), "{seen:?}");
    assert!(seen.contains(&ClientEvent::MachinesChanged), "{seen:?}");

    // Catalog: watch, the change event, the value.
    assert!(c.catalog(am.clone()).is_none());
    assert!(matches!(
        c.watch_catalog("nope".into()),
        Err(FfiError::NotFound { .. })
    ));
    c.watch_catalog(am.clone()).unwrap();
    let change = catalog_change(&cats, &am).await;
    assert!(change.revision.is_some(), "{change:?}");
    let cat = until("a live catalog", || {
        c.catalog(am.clone()).filter(|c| !c.stale)
    })
    .await;
    assert_eq!(cat.machine_id, am);
    // The source's home (its HOME), through the hub.
    let a_home = a.dir.join("home").to_str().unwrap().to_owned();
    assert_eq!(cat.home.as_deref(), Some(a_home.as_str()));
    assert_eq!(cat.runtimes.len(), 2, "{:?}", cat.runtimes);
    assert!(cat.runtimes.iter().all(|r| r.freshness == Freshness::Live));
    let (edit, edit_terms) = tab(&cat, "main", "edit");
    assert_eq!(edit_terms.len(), 2);
    match edit.layout.as_ref().unwrap() {
        LayoutNode::Split {
            first,
            second,
            ratio,
            ..
        } => {
            assert!(*ratio > 0.0 && *ratio < 1.0);
            assert_eq!(
                **first,
                LayoutNode::Leaf {
                    pane_id: edit.pane_ids[0].clone()
                }
            );
            assert_eq!(
                **second,
                LayoutNode::Leaf {
                    pane_id: edit.pane_ids[1].clone()
                }
            );
        }
        other => panic!("{other:?}"),
    }
    let ws = cat
        .workspaces
        .iter()
        .find(|w| w.id == edit.workspace_id)
        .unwrap();
    assert!(ws.tab_ids.contains(&edit.id));
    let t1 = cat
        .terminals
        .iter()
        .find(|t| t.id == edit_terms[0])
        .unwrap();
    assert_eq!(t1.placement.len(), 1);
    assert_eq!(t1.placement[0].tab_id, edit.id);

    // Commands: one generic submit; the runtime follows from the input.
    let r = c
        .submit(
            am.clone(),
            "workspace.rename".into(),
            json!({"workspace_id": ws.id, "label": "renamed-by-ffi"}).to_string(),
            RuntimeSelection::Automatic,
            20_000,
            None,
        )
        .await
        .unwrap();
    assert_eq!(r.status, SubmitStatus::Accepted, "{r:?}");
    assert_eq!(r.runtime_id, ws.runtime_id);
    let rec = c
        .command_get(am.clone(), r.command_id.clone())
        .await
        .unwrap();
    assert_eq!(rec.state, CommandState::Submitted);
    assert_eq!(rec.kind, "workspace.rename");
    // The record names its target objects, also via command_get.
    assert_eq!(rec.workspace_id.as_deref(), Some(ws.id.as_str()));
    assert_eq!(rec.runtime_id.as_deref(), Some(ws.runtime_id.as_str()));
    assert_eq!((rec.tab_id.clone(), rec.pane_id.clone(), rec.terminal_id.clone()), (None, None, None));
    assert_eq!(r.command.as_ref().unwrap().workspace_id, rec.workspace_id);
    assert!(!r.tracked, "{r:?}");
    // Runtime capabilities with option suffixes reach the client (G6).
    let main_rt = cat.runtimes.iter().find(|r| r.session_name == "main").unwrap();
    for cap in [
        "workspace.close:keep",
        "workspace.close:group",
        "workspace.move:group",
        "worktree.remove:path",
        "workspace.rename:auto",
        "terminal.view",
    ] {
        assert!(main_rt.capabilities.iter().any(|c| c == cap), "{cap}: {main_rt:?}");
    }
    let lite_rt = cat.runtimes.iter().find(|r| r.session_name == "lite").unwrap();
    assert!(!lite_rt.capabilities.iter().any(|c| c == "worktree.remove:path"));
    assert!(lite_rt.capabilities.iter().any(|c| c == "workspace.close:group"));
    // Per-terminal status and agent fields are carried (G5); the fake
    // cannot tell whether a shell is busy.
    assert!(cat.terminals.iter().all(|t| t.busy.is_none()));
    loop {
        catalog_change(&cats, &am).await;
        let cat = c.catalog(am.clone()).unwrap();
        if cat.workspaces.iter().any(|w| w.label == "renamed-by-ffi") {
            break;
        }
    }
    // Two runtimes support workspace.create: a local refusal.
    let e = c
        .submit(
            am.clone(),
            "workspace.create".into(),
            json!({"folder": "/tmp"}).to_string(),
            RuntimeSelection::Automatic,
            5000,
            None,
        )
        .await
        .unwrap_err();
    assert!(matches!(e, FfiError::InvalidInput { .. }), "{e:?}");
    let e = c
        .submit(
            am.clone(),
            "workspace.rename".into(),
            "[]".into(),
            RuntimeSelection::Automatic,
            5000,
            None,
        )
        .await
        .unwrap_err();
    assert!(matches!(e, FfiError::InvalidInput { .. }), "{e:?}");
    // Refused by the source: a result, not an error, with the code.
    let r = c
        .submit(
            am.clone(),
            "workspace.rename".into(),
            json!({"workspace_id": "ws_nope", "label": "x"}).to_string(),
            RuntimeSelection::Spec(ws.runtime_id.clone()),
            20_000,
            None,
        )
        .await
        .unwrap();
    assert_eq!(r.status, SubmitStatus::Rejected, "{r:?}");
    assert!(r.error_code.is_some(), "{r:?}");
    let e = c
        .command_get(am.clone(), "cmd_nope".into())
        .await
        .unwrap_err();
    assert!(
        matches!(&e, FfiError::Refused { code, .. } if code == "command_not_found"),
        "{e:?}"
    );
    let wts = c
        .worktrees(am.clone(), ws.runtime_id.clone(), ws.id.clone())
        .await
        .unwrap();
    assert!(!wts.is_empty());
    // The richer list (G1/G9): flags, and the fake's dirtiness.
    assert!(wts[0].is_main && !wts[0].is_linked, "{wts:?}");
    assert!(wts[1..].iter().all(|w| w.is_linked && !w.is_main), "{wts:?}");
    assert!(wts.iter().any(|w| w.dirty == Some(true) && w.changes == Some(1)), "{wts:?}");
    assert!(wts.iter().all(|w| !w.bare && !w.prunable && w.last_commit_at.is_none()));

    // A rendered view (lite): bytes out, semantic input in.
    let (lite, lterms) = tab(&cat, "lite", "1");
    let lt = lterms[0].clone();
    let rv = c
        .open_view(
            am.clone(),
            ViewTarget::Tab {
                tab_id: lite.id.clone(),
            },
            80,
            24,
            light(),
            20_000,
            vec![],
            None,
        )
        .await
        .unwrap();
    let info = rv.info();
    assert_eq!(info.mode, ViewMode::Rendered);
    assert_eq!(info.machine_id, am);
    assert_eq!(info.tab_id.as_deref(), Some(lite.id.as_str()));
    assert_eq!(
        info.members
            .iter()
            .map(|m| m.terminal_id.clone())
            .collect::<Vec<_>>(),
        lterms
    );
    view_until(&rv, "a full frame", |e| {
        matches!(e, ViewEvent::Output { terminal_id, kind: OutputKind::Full, data, .. }
                 if *terminal_id == lt && !data.is_empty())
    })
    .await;
    rv.clone()
        .text(lt.clone(), "hello ffi".into())
        .await
        .unwrap();
    rv.clone()
        .key(
            lt.clone(),
            KeyInput {
                key: "Enter".into(),
                modifiers: 0,
                phase: None,
                repeat: false,
                repeat_count: None,
                shifted_codepoint: None,
                generated_text: None,
                tracks_release: false,
                physical_key_id: None,
            },
        )
        .await
        .unwrap();
    view_until(&rv, "the typed text", |e| {
        output_text(std::slice::from_ref(e), &lt).contains("hello ffi")
    })
    .await;
    let e = rv
        .clone()
        .bytes(lt.clone(), b"x".to_vec())
        .await
        .unwrap_err();
    assert!(matches!(e, FfiError::InvalidInput { .. }), "{e:?}");
    rv.clone().focus(true).await.unwrap();
    rv.clone()
        .theme(Theme {
            appearance: "dark".into(),
            foreground: "#ffffff".into(),
            background: "#000000".into(),
            palette: vec![],
        })
        .await
        .unwrap();

    // A stream view (main): raw bytes both ways.
    let (run, rterms) = tab(&cat, "main", "run");
    let st = rterms[0].clone();
    let sv = c
        .open_view(
            am.clone(),
            ViewTarget::Tab {
                tab_id: run.id.clone(),
            },
            80,
            24,
            light(),
            20_000,
            vec![TerminalSize {
                terminal_id: st.clone(),
                cols: 60,
                rows: 20,
            }],
            None,
        )
        .await
        .unwrap();
    assert_eq!(sv.info().mode, ViewMode::Stream);
    // The fake stream view sizes each terminal by the client's size for it.
    assert!(sv.info().terminal_sizes);
    view_until(&sv, "a full frame", |e| {
        matches!(e, ViewEvent::Output { terminal_id, kind: OutputKind::Full, .. } if *terminal_id == st)
    })
    .await;
    sv.clone()
        .bytes(st.clone(), b"echo ffi-stream\r".to_vec())
        .await
        .unwrap();
    let mut got = Vec::new();
    view_until(&sv, "the echo", |e| {
        got.push(e.clone());
        output_text(&got, &st).contains("ffi-stream")
    })
    .await;
    sv.clone()
        .automatic(st.clone(), b"\x1b[0n".to_vec())
        .await
        .unwrap();
    let e = sv.clone().text(st.clone(), "x".into()).await.unwrap_err();
    assert!(matches!(e, FfiError::InvalidInput { .. }), "{e:?}");
    sv.clone().resize(100, 30, vec![]).await.unwrap();
    let e = sv.clone().resize(1, 1, vec![]).await.unwrap_err();
    assert!(matches!(e, FfiError::InvalidInput { .. }), "{e:?}");
    let sized = |cols| TerminalSize {
        terminal_id: st.clone(),
        cols,
        rows: 20,
    };
    sv.clone().resize(100, 30, vec![sized(70)]).await.unwrap();
    let e = sv.clone().resize(100, 30, vec![sized(1)]).await.unwrap_err();
    assert!(matches!(e, FfiError::InvalidInput { .. }), "{e:?}");
    let e = sv
        .clone()
        .resize(100, 30, vec![sized(70), sized(80)])
        .await
        .unwrap_err();
    assert!(matches!(e, FfiError::InvalidInput { .. }), "a terminal named twice: {e:?}");
    // (The source's view id differs from the client's.)
    let views = fake_views(&a);
    let source_view = views.iter().find(|v| v["mode"] == "stream").unwrap();
    let inputs = a.call(
        "fake.view_inputs",
        json!({"view_id": source_view["view_id"]}),
    );
    let typed: String = inputs
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|i| i["text"].as_str())
        .collect();
    assert!(typed.contains("echo ffi-stream\r"), "{inputs}");
    wait_fake_views(&a, 2);

    // Close: the last events end with Closed, then the stream ends.
    rv.clone().close().await.unwrap();
    let tail = view_until(&rv, "closed", |e| matches!(e, ViewEvent::Closed { .. })).await;
    assert!(matches!(tail.last(), Some(ViewEvent::Closed { code, .. }) if code == "closed"));
    assert!(rv.clone().next_events().await.is_none());
    assert_eq!(rv.info().closed.unwrap().code, "closed");
    let e = rv.clone().focus(true).await.unwrap_err();
    assert!(matches!(e, FfiError::ViewClosed { .. }), "{e:?}");
    wait_fake_views(&a, 1);
    // Releasing a view object closes it in the background.
    drop(sv);
    wait_fake_views(&a, 0);

    // The other machine works the same way.
    c.watch_catalog(bm.clone()).unwrap();
    let bcat = until("B's catalog", || c.catalog(bm.clone()).filter(|c| !c.stale)).await;
    let (brun, _) = tab(&bcat, "main", "run");
    let bv = c
        .open_view(
            bm.clone(),
            ViewTarget::Tab {
                tab_id: brun.id.clone(),
            },
            80,
            24,
            light(),
            20_000,
            vec![],
            None,
        )
        .await
        .unwrap();
    assert_eq!(bv.info().machine_id, bm);
    wait_fake_views(&b, 1);

    // Closing a stream wakes its pending pull; shutdown ends the others.
    let pending = tokio::spawn(events.clone().next());
    tokio::time::sleep(Duration::from_millis(100)).await;
    events.close();
    assert_eq!(pending.await.unwrap(), None);
    // (Changes of B's catalog are pending: take them first.)
    while let Ok(Some(_)) =
        tokio::time::timeout(Duration::from_millis(300), cats.clone().next()).await
    {}
    let pending = tokio::spawn(cats.clone().next());
    tokio::time::sleep(Duration::from_millis(100)).await;
    c.shutdown();
    assert_eq!(pending.await.unwrap(), None);
    let tail = view_until(&bv, "closed by the shutdown", |e| {
        matches!(e, ViewEvent::Closed { .. })
    })
    .await;
    assert!(
        matches!(tail.last(), Some(ViewEvent::Closed { code, .. }) if code == "client_shutdown"),
        "{tail:?}"
    );
    wait_fake_views(&b, 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_consumer_that_takes_no_events_is_bounded() {
    let w = World::new();
    let a = w.source("A").start();
    let ha = w.hub("HA", &a, &[]).start();
    let am = a.machine_id();
    wait_hub_online(&ha, std::slice::from_ref(&am)).await;
    let c = YahuiClient::from_invites(
        vec![ha.device("phone", "control").into()],
        ClientConfig {
            view_queue_bytes: 256 * 1024,
            ..config()
        },
    )
    .unwrap();
    c.wait_discovery().await.unwrap();
    c.watch_catalog(am.clone()).unwrap();
    let cat = until("a live catalog", || {
        c.catalog(am.clone()).filter(|c| !c.stale)
    })
    .await;

    // Rendered: frames that are not taken replace each other, so the queue
    // holds one frame however many were painted.
    let (lite, lterms) = tab(&cat, "lite", "1");
    let lt = lterms[0].clone();
    let rv = c
        .open_view(
            am.clone(),
            ViewTarget::Tab {
                tab_id: lite.id.clone(),
            },
            80,
            24,
            light(),
            20_000,
            vec![],
            None,
        )
        .await
        .unwrap();
    view_until(&rv, "a full frame", |e| {
        matches!(
            e,
            ViewEvent::Output {
                kind: OutputKind::Full,
                ..
            }
        )
    })
    .await;
    let n = 200u64;
    let r = a.call(
        "fake.flood",
        json!({"session": "lite", "terminal_id": "term-1", "count": n, "size": 20000, "marker": "frame"}),
    );
    assert_eq!(r["done"], true);
    let last = format!("frame-{}", n - 1);
    let mut taken = Vec::new();
    let mut most_queued = 0;
    loop {
        // A slow consumer: one pull every 300 ms.
        tokio::time::sleep(Duration::from_millis(300)).await;
        most_queued = most_queued.max(rv.queued_output_bytes());
        let batch = rv.clone().next_events_timeout(0).await.unwrap();
        let done = output_text(&batch, &lt).contains(&last);
        taken.extend(batch);
        if done {
            break;
        }
        assert!(taken.len() < 1000, "never saw {last}");
    }
    let outs = taken
        .iter()
        .filter(|e| matches!(e, ViewEvent::Output { .. }))
        .count();
    eprintln!("{outs} of {n} frames taken; at most {most_queued} bytes queued");
    assert!(outs < (n as usize) / 4, "{outs} frames taken");
    assert!(most_queued < 256 * 1024, "{most_queued}");
    assert!(taken.iter().all(|e| !matches!(e, ViewEvent::Closed { .. })));

    // Stream: appended bytes cannot be replaced; past the bound the untaken
    // output is dropped, the protocol view is closed on the hub, and once
    // this consumer takes what is left the library reopens the view: a
    // `Reset { reopened }`, the members and a fresh full frame, never a
    // `Closed` (00 网络 "溢出不是错误").
    //
    // The overflow is owed only when the untaken appended output passes the
    // bound; a consumer that takes in time gets every byte
    // and no repaint. So this consumer takes nothing until the overflow has
    // happened, and the sizes fix how often it can happen: the first four
    // chunks pass the bound (4 · 65545 > 256 KiB) whatever the delivery
    // timing, and the at most three chunks a reopened view can receive do
    // not (3 · 65545 < 256 KiB), so there is exactly one recovery.
    let (run, rterms) = tab(&cat, "main", "run");
    let st = rterms[0].clone();
    let sv = c
        .open_view(
            am.clone(),
            ViewTarget::Tab {
                tab_id: run.id.clone(),
            },
            80,
            24,
            light(),
            20_000,
            vec![],
            None,
        )
        .await
        .unwrap();
    view_until(&sv, "a full frame", |e| {
        matches!(e, ViewEvent::Output { terminal_id, kind: OutputKind::Full, .. } if *terminal_id == st)
    })
    .await;
    wait_fake_views(&a, 2);
    let first_source_view = fake_views(&a)
        .into_iter()
        .find(|v| v["session"] == "main")
        .expect("the stream view on the source")["view_id"]
        .clone();
    let bound = 256 * 1024;
    let chunks = 7;
    let chunk = |i: usize| format!("{}chunk-{i}\r\n", ".".repeat(64 * 1024));
    assert!(4 * chunk(0).len() > bound && 3 * chunk(0).len() < bound);
    for i in 0..chunks {
        a.call(
            "fake.output",
            json!({"session": "main", "terminal_id": "term-3", "text": chunk(i)}),
        );
    }
    let first_id = sv.info().view_id;
    // Taking nothing: the library's overflow closes the first protocol view
    // on the hub, hence on the source.
    until("the overflow to close the first stream view", || {
        (!fake_views(&a)
            .iter()
            .any(|v| v["view_id"] == first_source_view))
        .then_some(())
    })
    .await;
    // Then: no output of the old view (all of it was dropped), the reset, a
    // full frame and (if the reopen came before the last chunks were
    // written) appended bytes, up to the last chunk.
    let last = format!("chunk-{}", chunks - 1);
    let mut reopened = false;
    let mut screen: Vec<u8> = Vec::new();
    let tail = view_until(&sv, "the repaint", |e| {
        match e {
            ViewEvent::Reset { reopened: true, .. } => {
                reopened = true;
                screen.clear();
            }
            ViewEvent::Output {
                kind,
                data,
                terminal_id,
                ..
            } if *terminal_id == st => {
                assert!(reopened, "output of the overflowed view was not dropped");
                if *kind == OutputKind::Full {
                    screen.clear();
                }
                screen.extend_from_slice(data);
            }
            _ => {}
        }
        String::from_utf8_lossy(&screen).contains(&last)
    })
    .await;
    assert!(tail.iter().all(|e| !matches!(e, ViewEvent::Closed { .. })));
    let info = sv.info();
    assert_eq!(info.recoveries, 1);
    assert_ne!(info.view_id, first_id);
    assert!(info.closed.is_none());
    // The old protocol view is gone; the rendered one and the new stream
    // view are open.
    wait_fake_views(&a, 2);
    sv.clone().bytes(st.clone(), b"x".to_vec()).await.unwrap();
    c.shutdown();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn enqueued_input_is_ordered_and_failures_name_the_item() {
    let w = World::new();
    let a = w.source("A").start();
    let ha = w.hub("HA", &a, &[]).start();
    let am = a.machine_id();
    wait_hub_online(&ha, std::slice::from_ref(&am)).await;
    let c =
        YahuiClient::from_invites(vec![ha.device("phone", "control").into()], config()).unwrap();
    c.wait_discovery().await.unwrap();
    c.watch_catalog(am.clone()).unwrap();
    let cat = until("a live catalog", || {
        c.catalog(am.clone()).filter(|c| !c.stale)
    })
    .await;
    let (run, rterms) = tab(&cat, "main", "run");
    let st = rterms[0].clone();
    let sv = c
        .open_view(
            am.clone(),
            ViewTarget::Tab {
                tab_id: run.id.clone(),
            },
            80,
            24,
            light(),
            20_000,
            vec![],
            None,
        )
        .await
        .unwrap();
    // Before a full frame of the terminal: refused at once, typed.
    // (The open result may race the first frame, so only check the type
    // when it is refused.)
    if let Err(e) = sv.enqueue_bytes(st.clone(), b"early".to_vec()) {
        assert!(
            matches!(
                e,
                FfiError::NotReady {
                    reason: NotReadyReason::NoFrame,
                    ..
                }
            ),
            "{e:?}"
        );
    }
    view_until(&sv, "a full frame", |e| {
        matches!(e, ViewEvent::Output { terminal_id, kind: OutputKind::Full, .. } if *terminal_id == st)
    })
    .await;
    let fv = fake_views(&a);
    let vid = fv[0]["view_id"].as_str().unwrap().to_owned();
    let before = a.call("fake.view_inputs", json!({"view_id": vid}));
    let skip = before.as_array().unwrap().len();

    // Synchronous, ordered, pipelined.
    let mut ids = Vec::new();
    for i in 0..40 {
        ids.push(
            sv.enqueue_bytes(st.clone(), format!("[{i}]").into_bytes())
                .unwrap(),
        );
    }
    assert!(ids.windows(2).all(|w| w[0] < w[1]));
    let want: Vec<String> = (0..40).map(|i| format!("[{i}]")).collect();
    let got = until("40 inputs", || {
        let v = a.call("fake.view_inputs", json!({"view_id": vid}));
        let t: Vec<String> = v.as_array().unwrap()[skip..]
            .iter()
            .filter_map(|i| i["text"].as_str().map(str::to_owned))
            .collect();
        (t.len() >= 40).then_some(t)
    })
    .await;
    assert_eq!(got, want);

    // A refusal is reported as `InputFailed` naming the item.
    a.call(
        "fake.view_input_fail",
        json!({"view_id": vid, "reason": "target_gone"}),
    );
    let bad = sv.enqueue_bytes(st.clone(), b"bad".to_vec()).unwrap();
    let tail = view_until(&sv, "the failure", |e| {
        matches!(e, ViewEvent::InputFailed { .. })
    })
    .await;
    match tail.last() {
        Some(ViewEvent::InputFailed { item, failure, .. }) => {
            assert_eq!(*item, bad);
            assert!(
                matches!(failure, InputFailure::Refused { code, .. } if code == "target_stale"),
                "{failure:?}"
            );
        }
        other => panic!("{other:?}"),
    }
    // Resize and focus go through the same queue.
    sv.enqueue_resize(100, 30, vec![]).unwrap();
    sv.enqueue_focus(true).unwrap();
    sv.clone().focus(false).await.unwrap();
    let v = a.call("fake.view_inputs", json!({"view_id": vid}));
    let tail: Vec<serde_json::Value> = v
        .as_array()
        .unwrap()
        .iter()
        .rev()
        .take(3)
        .rev()
        .cloned()
        .collect();
    assert_eq!(
        tail,
        [
            json!({"type": "resize", "cols": 100, "rows": 30}),
            json!({"type": "focus", "focused": true}),
            json!({"type": "focus", "focused": false}),
        ]
    );
    // A focus naming a member terminal reaches the backend with that
    // terminal (its native id): Herdr focuses its pane.
    sv.enqueue_focus_terminal(true, st.clone()).unwrap();
    let last = until("the focus with its terminal", || {
        let v = a.call("fake.view_inputs", json!({"view_id": vid}));
        v.as_array()
            .unwrap()
            .last()
            .filter(|i| i["type"] == "focus" && i["terminal"].is_string())
            .cloned()
    })
    .await;
    assert_eq!(last["focused"], json!(true), "{last}");
    c.shutdown();
}

fn walk(nodes: &[SidebarNode], out: &mut Vec<SidebarNode>) {
    for n in nodes {
        out.push(n.clone());
        walk(&n.children, out);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sidebar_model_projects_all_machines_and_reports_changes() {
    let w = World::new();
    let a = w.source("A").start();
    let b = w.source("B").start();
    let ha = w.hub("HA", &a, &[&b]).start();
    let (am, bm) = (a.machine_id(), b.machine_id());
    wait_hub_online(&ha, &[am.clone(), bm.clone()]).await;
    let c =
        YahuiClient::from_invites(vec![ha.device("phone", "control").into()], config()).unwrap();
    c.wait_discovery().await.unwrap();
    let model = c.sidebar_model();
    let prefs = SidebarPrefs {
        machine_order: vec![bm.clone()],
        collapsed: vec![format!("machine:{am}")],
        ..SidebarPrefs::default()
    };
    // The model watches every machine's catalog; wait until both are in.
    let want = a.catalog().workspaces().count() + b.catalog().workspaces().count();
    let first = until("both catalogs in the sidebar", || {
        let u = model.update(prefs.clone());
        let mut all = Vec::new();
        for part in [&u.sidebar.shared_projects, &u.sidebar.machines] {
            walk(part, &mut all);
        }
        (all.iter()
            .filter(|n| n.kind == SidebarKind::Workspace)
            .count()
            == want)
            .then_some(u)
    })
    .await;
    let s = &first.sidebar;
    assert_eq!(
        s.machines
            .iter()
            .map(|m| m.machine_id.clone().unwrap())
            .collect::<Vec<_>>(),
        [bm.clone(), am.clone()]
    );
    assert!(s.machines[1].collapsed && !s.machines[0].collapsed);
    assert!(!s.shared_projects.is_empty(), "the same fake world on both");
    let mut all = Vec::new();
    walk(&s.shared_projects, &mut all);
    let ws = all
        .iter()
        .find(|n| n.kind == SidebarKind::Workspace && n.machine_id.as_deref() == Some(am.as_str()))
        .unwrap();
    assert!(
        ws.actions.iter().any(|x| x.kind == "workspace.rename"),
        "{ws:?}"
    );
    assert!(ws.runtime_id.is_some() && ws.backend.is_some());
    // Nothing changed: an empty change set.
    let again = model.update(prefs.clone());
    assert_eq!(again.changes, SidebarChanges::default());
    assert_eq!(again.sidebar, first.sidebar);
    // A rename on A: that workspace's row changes (it leaves the shared
    // project "Beta" for A's own group).
    let beta = a
        .catalog()
        .workspaces()
        .find(|w| w.label == "Beta")
        .unwrap()
        .id
        .to_string();
    a.apply(
        "workspace.rename",
        json!({"workspace_id": "ws-2", "label": "Solo"}),
    );
    let u = until("the rename", || {
        let u = model.update(prefs.clone());
        (!u.changes.changed.is_empty() || !u.changes.added.is_empty()).then_some(u)
    })
    .await;
    let id = format!("workspace:{beta}");
    assert!(
        u.changes.changed.contains(&id) || u.changes.added.contains(&id),
        "{:?}",
        u.changes
    );
    let mut all = Vec::new();
    walk(&u.sidebar.machines, &mut all);
    assert!(all.iter().any(|n| n.id == id && n.title == "Solo"));
    // The stateless call gives the same projection.
    assert_eq!(c.sidebar(prefs.clone()), u.sidebar);
    c.shutdown();
}

fn light() -> Theme {
    Theme {
        appearance: "light".into(),
        foreground: "#24292f".into(),
        background: "#ffffff".into(),
        palette: vec![],
    }
}
