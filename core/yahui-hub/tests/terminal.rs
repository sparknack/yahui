//! Terminal views through real hubs and fake sources: routing by view,
//! both view modes, permissions and limits, membership and close, the
//! slow-consumer rules on the hub → client hop, link loss, hub loss and
//! failover between hubs.

mod common;

use common::*;
use serde_json::json;
use std::time::{Duration, Instant};
use yahui_client::{
    ClientOptions, ConnectOptions, Key, NotReady, Target, View, ViewError, ViewEvent,
};
use yahui_protocol::terminal::{Base64Bytes, TerminalViewInput, Theme};
use yahui_protocol::{MachineId, TerminalId};

/// A client whose sockets have a small receive buffer, so that a paused
/// reader stalls the hub quickly. Its frames go uncompressed: the fake's
/// filler output would compress to almost nothing and never fill a socket.
fn small_buffer_client(invites: Vec<yahui_client::Invite>) -> yahui_client::Client {
    let mut o: ClientOptions = fast_options();
    o.connect = ConnectOptions {
        recv_buffer: Some(16 * 1024),
        compression: false,
        ..o.connect
    };
    yahui_client::Client::start(invites, o)
}

fn text(v: &View, t: &TerminalId) -> String {
    v.screen(t.as_str()).map(|s| s.text()).unwrap_or_default()
}

/// Every output event until `pred` holds for one of them (or the view ends).
async fn outputs_until(
    v: &mut View,
    what: &str,
    pred: impl Fn(&yahui_protocol::terminal::OutputFrame) -> bool,
) -> (
    Vec<yahui_protocol::terminal::OutputFrame>,
    Option<(String, String)>,
) {
    let deadline = Instant::now() + TIMEOUT;
    let mut outs = Vec::new();
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match v.next_event(left).await {
            Some(ViewEvent::Output(o)) => {
                let done = pred(&o);
                outs.push(o);
                if done {
                    return (outs, None);
                }
            }
            Some(ViewEvent::Closed { code, message }) => return (outs, Some((code, message))),
            Some(_) => {}
            None => panic!("timed out waiting for {what}"),
        }
    }
}

fn marker(o: &yahui_protocol::terminal::OutputFrame, tag: &str) -> Vec<u64> {
    let s = String::from_utf8_lossy(&o.data.0);
    s.match_indices(tag)
        .filter_map(|(i, _)| {
            let rest = &s[i + tag.len()..];
            rest[..rest.find("\r\n")?].parse().ok()
        })
        .collect()
}

fn code_of(e: &yahui_client::CallError) -> String {
    e.code().unwrap_or_else(|| format!("{e}"))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn rendered_and_stream_views_through_a_hub() {
    let w = World::new();
    let a = w.source("A").start();
    let ha = w.hub("HA", &a, &[]).start();
    let cl = client(vec![ha.device("phone", "control")]);
    let am = a.machine_id();
    wait_machines(&cl, std::slice::from_ref(&am)).await;
    let mid = MachineId::from(am.as_str());
    // The terminal protocol is negotiated per machine like the catalog.
    let route = &cl.machine(&mid).unwrap().routes[0];
    assert_eq!(route.protocols.get("terminal"), Some(&1), "{route:?}");
    let caps = cl.hub_connection(0).unwrap().hello["capabilities"].clone();
    assert!(
        caps.as_array().unwrap().contains(&json!("terminal.view")),
        "{caps}"
    );

    // Rendered (lite): semantic input echoed by the fake.
    let (mut r, terms) = open_tab(&cl, &am, "lite", "1").await;
    assert_eq!(r.mode().as_str(), "rendered");
    assert_eq!(
        r.members()
            .iter()
            .map(|m| m.terminal_id.clone())
            .collect::<Vec<_>>(),
        terms
    );
    let t = terms[0].clone();
    r.wait_ready(t.as_str(), TIMEOUT).await.unwrap();
    r.type_text(&t, "hello rendered").await.unwrap();
    r.key(&t, &Key::Enter).await.unwrap();
    r.wait_text(Some(t.as_str()), "hello rendered", TIMEOUT)
        .await
        .unwrap();
    assert_eq!(r.next_input_seq(), 3);
    // Wrong-mode input is refused by the source (sent raw, bypassing the
    // client library's own check), and does not consume a seq.
    let conn = cl.hub_connection(0).unwrap();
    let e = conn
        .request(
            "terminal.view.send",
            json!({"view_id": r.view_id(), "seq": "3", "source_epoch": r.source_epoch(),
                   "terminal_id": t, "input": {"type": "bytes", "data": "eA=="}}),
        )
        .await
        .unwrap_err();
    assert_eq!(code_of(&e), "invalid_input");
    // The library refuses it locally.
    let e = r
        .send(
            Some(&t),
            TerminalViewInput::Bytes {
                data: Base64Bytes(b"x".to_vec()),
            },
        )
        .await
        .unwrap_err();
    assert!(matches!(e, ViewError::Invalid(_)), "{e}");
    r.focus(true).await.unwrap();
    assert_eq!(r.next_input_seq(), 4);

    // Stream (main): bytes typed through the screen's encoder.
    let (mut s, sterms) = open_tab(&cl, &am, "main", "run").await;
    assert_eq!(s.mode().as_str(), "stream");
    let st = sterms[0].clone();
    s.wait_ready(st.as_str(), TIMEOUT).await.unwrap();
    s.type_text(&st, "echo stream-ok").await.unwrap();
    s.key(&st, &Key::Enter).await.unwrap();
    s.wait_text(Some(st.as_str()), "echo stream-ok", TIMEOUT)
        .await
        .unwrap();
    let e = s
        .semantic(&st, vec![yahui_client::terminal::key_event(&Key::Enter)])
        .await
        .unwrap_err();
    assert!(matches!(e, ViewError::Invalid(_)), "{e}");
    let views = fake_views(&a);
    assert_eq!(views.len(), 2);
    let sv = views.iter().find(|v| v["mode"] == "stream").unwrap();
    let inputs = a.call("fake.view_inputs", json!({"view_id": sv["view_id"]}));
    let typed: String = inputs
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|i| i["text"].as_str())
        .collect();
    assert_eq!(typed, "echo stream-ok\r");
    // The client key the source sees is the hub's per-connection client id.
    assert!(sv["client_key"].as_str().unwrap().starts_with("c_"));

    // Close: the source view goes away; events stop.
    assert!(r.close().await.unwrap());
    wait_fake_views(&a, 1);
    assert!(s.close().await.unwrap());
    wait_fake_views(&a, 0);
}

/// `terminal.view.read_selection` goes to the view's source like an input
/// (routed by the view the hub recorded, not by a machine): the text comes
/// back with the line the terminal wrapped joined; another connection's
/// view is unknown; a stream view does not offer it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_selection_read_is_routed_by_its_view() {
    let w = World::new();
    let a = w.source("A").start();
    let ha = w.hub("HA", &a, &[]).start();
    let cl = client(vec![ha.device("phone", "control")]);
    let other = client(vec![ha.device("tablet", "control")]);
    let am = a.machine_id();
    wait_machines(&cl, std::slice::from_ref(&am)).await;
    wait_machines(&other, std::slice::from_ref(&am)).await;
    let (mut r, terms) = open_tab(&cl, &am, "lite", "1").await;
    let t = terms[0].clone();
    r.wait_ready(t.as_str(), TIMEOUT).await.unwrap();
    // More lines than the screen, the last one longer than the 80 columns
    // (the fake wraps it into two rows).
    let long = format!("SEL-{}", "x".repeat(90));
    let mut text: String = (0..30).map(|i| format!("line {i}\r\n")).collect();
    text.push_str(&long);
    a.call(
        "fake.output",
        json!({"session": "lite", "terminal_id": "term-1", "text": text}),
    );
    let (outs, closed) = outputs_until(&mut r, "the frame with the long line", |o| {
        String::from_utf8_lossy(&o.data.0).contains("SEL-")
    })
    .await;
    assert!(closed.is_none(), "{closed:?}");
    let frame = outs.last().unwrap();
    let rows = u64::from(frame.rows.unwrap());
    let top = frame.top_row.expect("a rendered frame says its top row");
    let last = top + rows - 1;
    let params = |rev: Option<u64>| {
        json!({"view_id": r.view_id(), "terminal_id": t, "source_epoch": r.source_epoch(),
               "anchor": {"row": last - 1, "col": 0}, "cursor": {"row": last, "col": 79},
               "content_revision": rev})
    };
    let conn = cl.hub_connection(0).unwrap();
    let got = conn
        .request("terminal.view.read_selection", params(frame.content_revision))
        .await
        .unwrap();
    assert_eq!(got, json!({"text": long}));
    // Not this connection's view.
    let e = other
        .hub_connection(0)
        .unwrap()
        .request("terminal.view.read_selection", params(None))
        .await
        .unwrap_err();
    assert_eq!(code_of(&e), "view_not_found");
    // The content moved on.
    a.call(
        "fake.output",
        json!({"session": "lite", "terminal_id": "term-1", "text": "\r\nmore"}),
    );
    let e = conn
        .request("terminal.view.read_selection", params(frame.content_revision))
        .await
        .unwrap_err();
    assert_eq!(code_of(&e), "content_stale");
    // A stream view's client copies from its own emulator.
    let (mut s, sterms) = open_tab(&cl, &am, "main", "run").await;
    s.wait_ready(sterms[0].as_str(), TIMEOUT).await.unwrap();
    let e = conn
        .request(
            "terminal.view.read_selection",
            json!({"view_id": s.view_id(), "terminal_id": sterms[0], "source_epoch": s.source_epoch(),
                   "anchor": {"row": 0, "col": 0}, "cursor": {"row": 0, "col": 1}}),
        )
        .await
        .unwrap_err();
    assert_eq!(code_of(&e), "capability_unavailable");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn permission_limit_and_foreign_views() {
    let w = World::new();
    let a = w.source("A").start();
    let ha = w.hub("HA", &a, &[]).start();
    let am = a.machine_id();
    let mid = MachineId::from(am.as_str());
    let c1 = client(vec![ha.device("one", "control")]);
    let c2 = client(vec![ha.device("two", "control")]);
    let ro = client(vec![ha.device("ro", "read")]);
    for c in [&c1, &c2, &ro] {
        wait_machines(c, std::slice::from_ref(&am)).await;
    }

    // A read-only device may not open or send; closing is allowed.
    let cat = wait_catalog(&ro, &am, "catalog", |_| true).await;
    let tab = tab_by_label(&cat.state, "main", "run");
    let e = ro
        .open_view(&mid, Target::Tab(tab.clone()), 80, 24, light_theme(), TIMEOUT)
        .await
        .unwrap_err();
    assert_eq!(e.code().as_deref(), Some("forbidden"), "{e}");
    let caps = ro.hub_connection(0).unwrap().hello["capabilities"].clone();
    assert!(!caps.as_array().unwrap().contains(&json!("terminal.view")));
    let roc = ro.hub_connection(0).unwrap();
    let r = roc
        .request("terminal.view.close", json!({"view_id": "tv_nope"}))
        .await
        .unwrap();
    assert_eq!(r, json!({"closed": false}));

    // MAX views per client connection; one more is refused by the hub.
    const MAX: usize = yahui_protocol::terminal::MAX_VIEWS_PER_CONNECTION;
    let mut views = Vec::new();
    for _ in 0..MAX {
        views.push(open_tab(&c1, &am, "main", "run").await.0);
    }
    let e = c1
        .open_view(&mid, Target::Tab(tab.clone()), 80, 24, light_theme(), TIMEOUT)
        .await
        .unwrap_err();
    assert_eq!(e.code().as_deref(), Some("resource_limit"), "{e}");
    if let ViewError::Refused(c) = &e {
        assert_eq!(c.api().unwrap().details.unwrap()["max_views"], MAX);
    }
    // Another client connection behind the same hub (one link to the
    // source) has its own.
    let (mut other, oterms) = open_tab(&c2, &am, "main", "run").await;
    wait_fake_views(&a, MAX + 1);

    // A view of another client is refused as if it did not exist.
    let c2conn = c2.hub_connection(0).unwrap();
    let foreign = views[0].view_id().to_owned();
    let e = c2conn
        .request(
            "terminal.view.send",
            json!({"view_id": foreign, "seq": "1", "source_epoch": views[0].source_epoch(),
                   "input": {"type": "focus", "focused": true}}),
        )
        .await
        .unwrap_err();
    assert_eq!(code_of(&e), "view_not_found");
    let r = c2conn
        .request("terminal.view.close", json!({"view_id": foreign}))
        .await
        .unwrap();
    assert_eq!(r, json!({"closed": false}));
    wait_fake_views(&a, MAX + 1);
    views[0].focus(true).await.unwrap();

    // Closing one frees a slot.
    views.remove(0).close().await.unwrap();
    views.push(open_tab(&c1, &am, "main", "run").await.0);

    // A client that goes away closes its views on the source.
    let t = oterms[0].clone();
    other.wait_ready(t.as_str(), TIMEOUT).await.unwrap();
    c1.shutdown();
    wait_fake_views(&a, 1);
    drop(views);
    other.type_text(&t, "still here\r").await.unwrap();
    other
        .wait_text(Some(t.as_str()), "still here", TIMEOUT)
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn membership_effects_reset_and_source_close_reach_the_client() {
    let w = World::new();
    let a = w.source("A").start();
    let ha = w.hub("HA", &a, &[]).start();
    let am = a.machine_id();
    let cl = client(vec![ha.device("phone", "control")]);
    wait_machines(&cl, std::slice::from_ref(&am)).await;

    let (mut v, terms) = open_tab(&cl, &am, "main", "edit").await;
    assert_eq!(terms.len(), 2);
    for t in &terms {
        v.wait_ready(t.as_str(), TIMEOUT).await.unwrap();
    }
    let fv = fake_views(&a);
    let vid = fv[0]["view_id"].as_str().unwrap().to_owned();

    // Membership change: only term-2 remains, with a new size.
    a.call(
        "fake.view_members",
        json!({"view_id": vid, "members": [{"terminal_id": "term-2", "cols": 30, "rows": 10}]}),
    );
    v.wait_until(TIMEOUT, "one member", |v| {
        v.members().len() == 1
            && v.members()[0].terminal_id == terms[1]
            && v.screen(terms[1].as_str())
                .is_some_and(|s| s.size() == (30, 10))
    })
    .await
    .unwrap();
    assert!(v.screen(terms[0].as_str()).is_none());

    // An effect.
    a.call(
        "fake.effect",
        json!({"view_id": vid, "kind": "clipboard", "text": "copied"}),
    );
    let mut got = None;
    while let Some(e) = v.next_event(TIMEOUT).await {
        if let ViewEvent::Clipboard(c) = e {
            got = Some(c.text);
            break;
        }
    }
    assert_eq!(got.as_deref(), Some("copied"));

    // A native reset: disconnected, then a new epoch and fresh frames.
    let epoch = v.source_epoch();
    a.call("fake.view_reset", json!({"view_id": vid, "hold": true}));
    v.wait_until(TIMEOUT, "disconnected", |v| v.source_epoch() != epoch)
        .await
        .unwrap();
    let e = v.type_text(&terms[1], "x").await.unwrap_err();
    assert!(
        matches!(
            e,
            ViewError::NotReady {
                reason: NotReady::Reconnecting | NotReady::NoFrame,
                ..
            }
        ),
        "{e}"
    );
    a.call("fake.view_reconnect", json!({"view_id": vid}));
    v.wait_ready(terms[1].as_str(), TIMEOUT).await.unwrap();
    v.type_text(&terms[1], "after-reset").await.unwrap();
    v.wait_text(Some(terms[1].as_str()), "after-reset", TIMEOUT)
        .await
        .unwrap();

    // The source closes the view: the client gets the reason; the hub
    // forgets the view.
    a.call(
        "fake.view_close",
        json!({"view_id": vid, "code": "target_gone"}),
    );
    let e = v
        .wait_until(TIMEOUT, "closed", |_| false)
        .await
        .unwrap_err();
    match e {
        ViewError::Closed { code, .. } => assert_eq!(code, "target_gone"),
        other => panic!("{other}"),
    }
    let conn = cl.hub_connection(0).unwrap();
    let e = conn
        .request(
            "terminal.view.send",
            json!({"view_id": v.view_id(), "seq": "9", "source_epoch": v.source_epoch(),
                   "input": {"type": "focus", "focused": true}}),
        )
        .await
        .unwrap_err();
    assert_eq!(code_of(&e), "view_not_found");
    wait_fake_views(&a, 0);

    // A client that disconnects closes its views on the source.
    let _keep = open_tab(&cl, &am, "main", "run").await;
    let _keep2 = open_tab(&cl, &am, "lite", "1").await;
    wait_fake_views(&a, 2);
    cl.hub_connection(0).unwrap().close();
    wait_fake_views(&a, 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stalled_client_gets_only_the_newest_rendered_frame_and_others_are_unaffected() {
    let w = World::new();
    let a = w.source("A").start();
    let ha = w.hub("HA", &a, &[]).start();
    let am = a.machine_id();
    let slow = small_buffer_client(vec![ha.device("slow", "control")]);
    let fast = client(vec![ha.device("fast", "control")]);
    wait_machines(&slow, std::slice::from_ref(&am)).await;
    wait_machines(&fast, std::slice::from_ref(&am)).await;

    // Both view the same tab; the fast one also views another tab.
    let (mut sv, terms) = open_tab(&slow, &am, "lite", "1").await;
    let (mut fv, _) = open_tab(&fast, &am, "lite", "1").await;
    let (mut fother, oterms) = open_tab(&fast, &am, "main", "run").await;
    let t = terms[0].clone();
    sv.wait_ready(t.as_str(), TIMEOUT).await.unwrap();
    fv.wait_ready(t.as_str(), TIMEOUT).await.unwrap();
    fother
        .wait_ready(oterms[0].as_str(), TIMEOUT)
        .await
        .unwrap();
    wait_catalog(&fast, &am, "fast catalog", |_| true).await;

    // The slow client stops reading; the fake paints 400 large frames.
    slow.hub_connection(0).unwrap().pause_reading(true);
    let n = 400u64;
    let r = a.call(
        "fake.flood",
        json!({"session": "lite", "terminal_id": "term-1", "count": n, "size": 60000,
               "marker": "frame", "every_ms": 1}),
    );
    let flood = r["flood_id"].clone();

    // Meanwhile the fast client's catalog and views keep up.
    let started = Instant::now();
    a.apply(
        "workspace.rename",
        json!({"workspace_id": "ws-1", "label": "during-flood"}),
    );
    wait_catalog(&fast, &am, "patch during the flood", |v| {
        ws_label(&v.state, "during-flood")
    })
    .await;
    let catalog_latency = started.elapsed();
    fother.type_text(&oterms[0], "other tab\r").await.unwrap();
    fother
        .wait_text(
            Some(oterms[0].as_str()),
            "other tab",
            Duration::from_secs(5),
        )
        .await
        .unwrap();
    let other_latency = started.elapsed();
    wait_sync("flood done", || {
        let st = a.call("fake.flood_status", json!({"flood_id": flood}));
        (st["done"] == true).then_some(())
    });
    let done_at = Instant::now();
    let last = format!("frame-{}", n - 1);
    fv.wait_text(Some(t.as_str()), &last, Duration::from_secs(5))
        .await
        .unwrap();
    let fast_tail = done_at.elapsed();
    eprintln!(
        "catalog patch {catalog_latency:?}, other view {other_latency:?}, fast view tail {fast_tail:?}"
    );
    assert!(
        catalog_latency < Duration::from_secs(2),
        "{catalog_latency:?}"
    );
    assert!(other_latency < Duration::from_secs(4), "{other_latency:?}");
    assert!(fast_tail < Duration::from_secs(2), "{fast_tail:?}");

    // The slow client resumes: stale frames were replaced, never queued.
    slow.hub_connection(0).unwrap().pause_reading(false);
    let (outs, closed) = outputs_until(&mut sv, "the newest frame", |o| {
        marker(o, "frame-").last() == Some(&(n - 1))
    })
    .await;
    assert!(closed.is_none(), "{closed:?}");
    let marks: Vec<u64> = outs
        .iter()
        .filter_map(|o| marker(o, "frame-").last().copied())
        .collect();
    eprintln!(
        "{} of {n} frames delivered to the stalled client",
        marks.len()
    );
    assert!(outs.iter().all(|o| o.kind.as_str() == "full"));
    assert!(marks.windows(2).all(|w| w[0] < w[1]), "{marks:?}");
    assert!(
        marks.len() < (n as usize) / 2,
        "{} frames delivered",
        marks.len()
    );
    // Nothing older follows.
    assert!(sv.next_event(Duration::from_millis(300)).await.is_none());
    sv.focus(true).await.unwrap();
}

/// The hub closes a stalled stream view explicitly (`event_overflow`, its
/// own rule); the client library reopens it by itself, so the
/// caller's view goes on with a fresh full frame of the current screen.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stalled_stream_view_is_closed_by_the_hub_and_reopened_by_the_client() {
    let w = World::new();
    let a = w.source("A").start();
    // A small per-terminal stream bound on the hub hop.
    let ha = w
        .hub("HA", &a, &[])
        .arg("--term-stream-bytes")
        .arg("262144")
        .start();
    let am = a.machine_id();
    let slow = small_buffer_client(vec![ha.device("slow", "control")]);
    let fast = client(vec![ha.device("fast", "control")]);
    wait_machines(&slow, std::slice::from_ref(&am)).await;
    wait_machines(&fast, std::slice::from_ref(&am)).await;
    let (mut sv, terms) = open_tab(&slow, &am, "main", "run").await;
    let (mut fv, _) = open_tab(&fast, &am, "main", "run").await;
    let t = terms[0].clone();
    sv.wait_ready(t.as_str(), TIMEOUT).await.unwrap();
    fv.wait_ready(t.as_str(), TIMEOUT).await.unwrap();

    slow.hub_connection(0).unwrap().pause_reading(true);
    // The producer is paced on the fast client's progress:
    // chunk i is written only once the fast client has received every chunk
    // before i - 1, so at most two chunks (≈ 2 × 87 KiB of notifications) are
    // ever unread by it, below the 256 KiB bound, however slowly this
    // machine runs the client. The stalled client reads nothing, so its
    // backlog grows to n chunks (16 MiB, far beyond the hub's bound plus
    // what the kernel buffers) and the hub must close it. Pacing also keeps
    // the source's own per-view backlog (1 MiB raw) from overflowing, so no
    // source repaint can stand in for the hub's close: every write is
    // `queued` (or `closed`, for the stalled view once the hub closed it).
    let n = 256u64;
    let size = 65536usize;
    let chunk = |i: u64| {
        let tag = format!("chunk-{i}\r\n");
        let mut d = ".".repeat(size - tag.len());
        d.push_str(&tag);
        d
    };
    let mut fouts = Vec::new();
    let mut fast_appended = 0usize;
    let started = Instant::now();
    for i in 0..n {
        let r = a.call(
            "fake.output",
            json!({"session": "main", "terminal_id": "term-3", "text": chunk(i)}),
        );
        for v in r["views"].as_array().unwrap() {
            let what = v["result"].as_str().unwrap();
            assert!(what == "queued" || what == "closed", "chunk {i}: {r}");
        }
        // Wait until the fast client has every chunk before i - 1.
        let want = (i as usize).saturating_sub(1) * size;
        while fast_appended < want {
            let (outs, fclosed) =
                outputs_until(&mut fv, "the fast client's progress", |_| true).await;
            assert!(
                fclosed.is_none(),
                "fast view closed at chunk {i}: {fclosed:?}"
            );
            for o in outs {
                if o.kind.as_str() == "append" {
                    fast_appended += o.data.0.len();
                }
                fouts.push(o);
            }
        }
    }
    // The fast client follows the whole stream.
    let last = format!("chunk-{}\r\n", n - 1);
    if !fouts
        .last()
        .is_some_and(|o| String::from_utf8_lossy(&o.data.0).ends_with(&last))
    {
        let (outs, fclosed) = outputs_until(&mut fv, "the last chunk (fast)", |o| {
            String::from_utf8_lossy(&o.data.0).ends_with(&last)
        })
        .await;
        assert!(fclosed.is_none(), "{fclosed:?}");
        fouts.extend(outs);
    }
    let took = started.elapsed();
    eprintln!(
        "paced stream: {n} chunks of {size} bytes in {took:?} ({:.1} MB/s)",
        (n as usize * size) as f64 / took.as_secs_f64() / 1e6
    );
    // In order, without gaps, from the first chunk to the last.
    let all: Vec<u8> = fouts
        .iter()
        .filter(|o| o.kind.as_str() == "append")
        .flat_map(|o| o.data.0.iter().copied())
        .collect();
    assert!(
        all == (0..n)
            .flat_map(|i| chunk(i).into_bytes())
            .collect::<Vec<_>>()
    );

    // The stalled client's protocol view was closed by the hub with a
    // reason (`event_overflow`); what it got before is a consistent stream
    // (no gap, no reorder). The library reopened the view by itself.
    let first_id = sv.view_id();
    slow.hub_connection(0).unwrap().pause_reading(false);
    let deadline = Instant::now() + TIMEOUT;
    let mut outs = Vec::new();
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match sv.next_event(left).await {
            Some(ViewEvent::Output(o)) => outs.push(o),
            Some(ViewEvent::Reset { reopened: true, .. }) => break,
            Some(ViewEvent::Closed { code, message }) => panic!("closed: {code}: {message}"),
            Some(_) => {}
            None => panic!("timed out waiting for the reopen"),
        }
    }
    let r = sv.recoveries();
    assert_eq!(r.count, 1, "{r:?}");
    assert_eq!(
        r.last_reason.as_deref(),
        Some("event_overflow"),
        "the hub's code"
    );
    assert_ne!(sv.view_id(), first_id);
    let mut runs: Vec<Vec<u64>> = vec![Vec::new()];
    for o in &outs {
        if o.kind.as_str() == "full" {
            runs.push(Vec::new());
        }
        runs.last_mut().unwrap().extend(marker(o, "chunk-"));
    }
    for r in &runs {
        assert!(
            r.windows(2).all(|w| w[1] == w[0] + 1),
            "gap or reorder: {r:?}"
        );
    }
    eprintln!(
        "stalled client got {} outputs ({} runs) before the close",
        outs.len(),
        runs.len()
    );
    // The reopen gives a fresh full frame of the current screen; the old
    // source view was closed, the new one replaces it, the fast client's
    // stays.
    sv.wait_text(Some(t.as_str()), &format!("chunk-{}", n - 1), TIMEOUT)
        .await
        .unwrap();
    wait_fake_views(&a, 2);
    sv.type_text(&t, "reopened\r").await.unwrap();
    sv.wait_text(Some(t.as_str()), "reopened", TIMEOUT)
        .await
        .unwrap();
    assert!(sv.closed().is_none());
    fv.drain();
    assert_eq!(fv.recoveries().count, 0, "the fast view was never reopened");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_flooded_view_does_not_delay_catalog_patches_on_the_same_connection() {
    let w = World::new();
    let a = w.source("A").start();
    let ha = w.hub("HA", &a, &[]).start();
    let am = a.machine_id();
    let cl = client(vec![ha.device("phone", "control")]);
    wait_machines(&cl, std::slice::from_ref(&am)).await;
    let (mut v, terms) = open_tab(&cl, &am, "lite", "1").await;
    let t = terms[0].clone();
    v.wait_ready(t.as_str(), TIMEOUT).await.unwrap();
    wait_catalog(&cl, &am, "catalog", |_| true).await;

    // A paced, effectively endless flood of 4 KB frames.
    let r = a.call(
        "fake.flood",
        json!({"session": "lite", "terminal_id": "term-1", "count": 1_000_000, "size": 4000,
               "marker": "frame", "every_ms": 1}),
    );
    let flood = r["flood_id"].clone();
    let written = || {
        a.call("fake.flood_status", json!({"flood_id": flood}))["written"]
            .as_u64()
            .unwrap()
    };
    // Frames are arriving.
    let mut before = 0;
    while before < 20 {
        match v.next_event(TIMEOUT).await.expect("flood frames") {
            ViewEvent::Output(_) => before += 1,
            ViewEvent::Closed { code, message } => panic!("closed: {code} {message}"),
            _ => {}
        }
    }
    let mut worst = Duration::ZERO;
    let mut frames_during = 0;
    for i in 0..10 {
        let label = format!("flooded-{i}");
        let round_start = written();
        a.apply(
            "workspace.rename",
            json!({"workspace_id": "ws-1", "label": label}),
        );
        let started = Instant::now();
        wait_catalog(&cl, &am, "patch during the flood", |c| {
            ws_label(&c.state, &label)
        })
        .await;
        worst = worst.max(started.elapsed());
        // The view was flooded in this round: a frame the fake wrote after
        // the round began reaches the client. It need not be there before
        // the patch: frames replace each other at every hop, and how long a
        // 32 KB frame takes from the fake through the bridge and the hub
        // depends on this machine's load, not on the hub's write order.
        loop {
            match v.next_event(TIMEOUT).await.expect("a frame of this round") {
                ViewEvent::Output(o) => {
                    frames_during += 1;
                    if marker(&o, "frame-").last() >= Some(&round_start) {
                        break;
                    }
                }
                ViewEvent::Closed { code, message } => panic!("closed: {code} {message}"),
                _ => {}
            }
        }
    }
    eprintln!(
        "worst catalog latency {worst:?} while flooding ({frames_during} frames taken meanwhile)"
    );
    assert!(worst < Duration::from_secs(1), "{worst:?}");
    // Nobody watches any more: the flood stops.
    v.close().await.unwrap();
    wait_sync("flood stopped", || {
        let st = a.call("fake.flood_status", json!({"flood_id": flood}));
        (st["done"] == true).then_some(())
    });
}

/// Link loss and hub loss end the protocol view (`runtime_offline`,
/// `hub_disconnected`); the caller's view reopens itself once the machine is
/// reachable again, refuses input meanwhile (`NotReady::Recovering`) and
/// replays nothing. A machine that does not come back within the recovery
/// bound ends the view with the original reason.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn link_loss_and_hub_loss_reopen_views_without_replay() {
    let w = World::new();
    let mut a = w.source("A").start();
    let b = w.source("B").start();
    let mut ha = w.hub("HA", &b, &[&a]).start();
    let am = a.machine_id();
    let cl = client(vec![ha.device("phone", "control")]);
    wait_machines(&cl, &[am.clone(), b.machine_id()]).await;

    // Link loss: the source dies while the view is open.
    let (mut v, terms) = open_tab(&cl, &am, "main", "run").await;
    let t = terms[0].clone();
    v.wait_ready(t.as_str(), TIMEOUT).await.unwrap();
    v.type_text(&t, "before-link-loss\r").await.unwrap();
    v.wait_text(Some(t.as_str()), "before-link-loss", TIMEOUT)
        .await
        .unwrap();
    let first_id = v.view_id();
    a.kill();
    wait_recovering(&mut v).await;
    let e = v.type_text(&t, "x").await.unwrap_err();
    assert!(
        matches!(
            e,
            ViewError::NotReady {
                reason: NotReady::Recovering,
                ..
            }
        ),
        "{e}"
    );
    let e = v
        .inputs()
        .enqueue(None, TerminalViewInput::Focus { focused: true })
        .unwrap_err();
    assert!(
        matches!(
            e,
            ViewError::NotReady {
                reason: NotReady::Recovering,
                ..
            }
        ),
        "{e}"
    );
    a.restart();
    assert_eq!(wait_reopened(&mut v, 0).await, "runtime_offline");
    assert_ne!(v.view_id(), first_id, "a new protocol view");
    v.type_text(&t, "after-link-loss\r").await.unwrap();
    v.wait_text(Some(t.as_str()), "after-link-loss", TIMEOUT)
        .await
        .unwrap();
    let fv = fake_views(&a);
    assert_eq!(fv.len(), 1);
    let inputs = a.call("fake.view_inputs", json!({"view_id": fv[0]["view_id"]}));
    assert_eq!(inputs.as_array().unwrap().len(), 1, "{inputs}");

    // Hub loss: the hub dies while a view of B (its local machine) is open.
    let bm = b.machine_id();
    let (mut hv, hterms) = open_tab(&cl, &bm, "main", "run").await;
    let ht = hterms[0].clone();
    hv.wait_ready(ht.as_str(), TIMEOUT).await.unwrap();
    hv.type_text(&ht, "before-hub-loss\r").await.unwrap();
    hv.wait_text(Some(ht.as_str()), "before-hub-loss", TIMEOUT)
        .await
        .unwrap();
    ha.kill();
    wait_recovering(&mut hv).await;
    // The source closes the views of the link that went away.
    wait_fake_views(&b, 0);
    ha.spawn();
    assert_eq!(wait_reopened(&mut hv, 0).await, "hub_disconnected");
    hv.type_text(&ht, "after-hub-loss\r").await.unwrap();
    hv.wait_text(Some(ht.as_str()), "after-hub-loss", TIMEOUT)
        .await
        .unwrap();
    // Nothing was replayed: the earlier input appears once.
    let screen = text(&hv, &ht);
    assert_eq!(screen.matches("before-hub-loss").count(), 1, "{screen}");
    let fv = fake_views(&b);
    assert_eq!(fv.len(), 1);
    let inputs = b.call("fake.view_inputs", json!({"view_id": fv[0]["view_id"]}));
    assert_eq!(inputs.as_array().unwrap().len(), 1, "{inputs}");
    // The first view (of A) followed both losses without ending.
    v.drain();
    assert!(v.closed().is_none(), "{:?}", v.closed());

    // A machine that does not come back: the view ends with the original
    // reason once the recovery bound (here 1 s without a route) passed.
    let mut opts = yahui_client::ViewOptions::default();
    opts.recovery.route_wait = Duration::from_secs(1);
    let cat = wait_catalog(&cl, &am, "catalog", |_| true).await;
    let tab = tab_by_label(&cat.state, "main", "run");
    let mut short = cl
        .open_view_with(
            &MachineId::from(am.as_str()),
            Target::Tab(tab),
            yahui_client::ViewSize::new(80, 24),
            light_theme(),
            TIMEOUT,
            opts,
        )
        .await
        .unwrap();
    short.wait_ready(t.as_str(), TIMEOUT).await.unwrap();
    // The library counts the bound from when the view's end reaches it,
    // which can be before `kill` returns here (this thread may run after
    // the hub's and the library's): the bound is counted from the kill.
    let started = Instant::now();
    a.kill();
    let e = short
        .wait_until(TIMEOUT, "the end", |_| false)
        .await
        .unwrap_err();
    match &e {
        ViewError::Closed { code, message } => {
            assert_eq!(code, "runtime_offline", "{message}")
        }
        other => panic!("{other}"),
    }
    assert!(started.elapsed() >= Duration::from_secs(1));
    assert_eq!(short.recoveries().count, 1);
    let e = short.type_text(&t, "x").await.unwrap_err();
    assert!(matches!(e, ViewError::Closed { .. }), "{e}");
}

fn test_theme(appearance: &str, foreground: &str, background: &str) -> Theme {
    Theme {
        appearance: appearance.into(),
        foreground: foreground.into(),
        background: background.into(),
        palette: vec![foreground.to_owned(); 16],
    }
}

/// The theme is view state like the size: the open carries it, and a
/// reopened view is opened with the latest one, also one given while it was
/// being reopened, so the new view has it before anything the caller sends
/// once it sees the reset (a focus that brings it to the front).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn open_and_reopen_carry_the_views_theme() {
    let w = World::new();
    let mut a = w.source("A").start();
    let b = w.source("B").start();
    let ha = w.hub("HA", &b, &[&a]).start();
    let am = a.machine_id();
    let cl = client(vec![ha.device("phone", "control")]);
    wait_machines(&cl, &[am.clone(), b.machine_id()]).await;

    let (mut v, terms) = open_tab(&cl, &am, "main", "run").await;
    let t = terms[0].clone();
    v.wait_ready(t.as_str(), TIMEOUT).await.unwrap();
    let fv = fake_views(&a);
    assert_eq!(fv.len(), 1);
    assert_eq!(fv[0]["theme"], json!(light_theme()), "the open's theme: {fv:?}");
    let inputs = a.call("fake.view_inputs", json!({"view_id": fv[0]["view_id"]}));
    assert_eq!(inputs, json!([]), "no theme input after the open");
    a.kill();
    wait_recovering(&mut v).await;
    let dark = test_theme("dark", "#c5c8c6", "#1b1d22");
    let during = v
        .inputs()
        .enqueue(None, TerminalViewInput::Theme(dark.clone()));
    a.restart();
    assert_eq!(wait_reopened(&mut v, 0).await, "runtime_offline");
    v.focus(true).await.unwrap();
    let fv = fake_views(&a);
    assert_eq!(fv.len(), 1);
    assert_eq!(fv[0]["theme"], json!(dark), "the reopen's theme: {fv:?}");
    let inputs = a.call("fake.view_inputs", json!({"view_id": fv[0]["view_id"]}));
    let kinds: Vec<_> = inputs
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["type"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(kinds, ["focus"], "{inputs}");
    // During the reopen a theme only set the view's theme.
    during.unwrap();
}

/// A hidden view (`visibility`) goes through the hub to the source, and the
/// library never reopens it: an end that would reopen a visible view ends a
/// hidden one with that reason (reopening would make it the tab's active
/// client again). Shown again before that, it is an ordinary view.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_hidden_view_is_not_reopened() {
    let w = World::new();
    let mut a = w.source("A").start();
    let b = w.source("B").start();
    let ha = w.hub("HA", &b, &[&a]).start();
    let am = a.machine_id();
    let cl = client(vec![ha.device("phone", "control")]);
    wait_machines(&cl, &[am.clone(), b.machine_id()]).await;

    let (mut v, terms) = open_tab(&cl, &am, "main", "run").await;
    let t = terms[0].clone();
    v.wait_ready(t.as_str(), TIMEOUT).await.unwrap();
    assert!(v.visibility_supported());
    v.set_visible(false).await.unwrap();
    v.set_visible(true).await.unwrap();
    v.type_text(&t, "shown-again\r").await.unwrap();
    v.wait_text(Some(t.as_str()), "shown-again", TIMEOUT)
        .await
        .unwrap();
    v.set_visible(false).await.unwrap();
    let fv = fake_views(&a);
    let inputs = a.call("fake.view_inputs", json!({"view_id": fv[0]["view_id"]}));
    let kinds: Vec<_> = inputs
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["type"].as_str().unwrap().to_owned() + &i["visible"].to_string())
        .collect();
    assert_eq!(
        kinds,
        ["visibilityfalse", "visibilitytrue", "bytesnull", "visibilityfalse"],
        "{inputs}"
    );

    a.kill();
    let e = v
        .wait_until(TIMEOUT, "the end", |_| false)
        .await
        .unwrap_err();
    match &e {
        ViewError::Closed { code, .. } => assert_eq!(code, "runtime_offline"),
        other => panic!("{other}"),
    }
    assert_eq!(v.recoveries().count, 0, "a hidden view is never reopened");
}

/// A view follows the machine's route: when its hub goes away it reopens
/// itself through the other hub (twice), and a hub that comes back does not
/// move it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn views_follow_the_selected_route_and_reopen_on_failover() {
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
    let all = vec![a.machine_id(), c.machine_id(), d.machine_id()];
    wait_machines(&cl, &all).await;
    let dm = d.machine_id();
    let mid = MachineId::from(dm.as_str());
    wait_catalog(&cl, &dm, "D via HA", |v| v.hub == 0).await;

    let (mut v, terms) = open_tab(&cl, &dm, "main", "run").await;
    assert_eq!(v.hub(), 0);
    let t = terms[0].clone();
    v.wait_ready(t.as_str(), TIMEOUT).await.unwrap();
    v.type_text(&t, "via-ha\r").await.unwrap();
    v.wait_text(Some(t.as_str()), "via-ha", TIMEOUT)
        .await
        .unwrap();
    // D's source sees one view, opened through HA's link.
    assert_eq!(fake_views(&d).len(), 1);

    ha.kill();
    assert_eq!(wait_reopened(&mut v, 0).await, "hub_disconnected");
    assert_eq!(v.hub(), 1, "reopened through HC");
    assert_eq!(cl.machine(&mid).unwrap().selected_hub, Some(1));
    wait_fake_views(&d, 1);
    let (v2, t2) = (&mut v, t.clone());
    v2.type_text(&t2, "via-hc\r").await.unwrap();
    v2.wait_text(Some(t2.as_str()), "via-hc", TIMEOUT)
        .await
        .unwrap();
    assert_eq!(text(v2, &t2).matches("via-ha").count(), 1);

    // HA comes back: routes are sticky, so D stays on HC and
    // the view on HC goes on.
    ha.spawn();
    cl.wait_for(TIMEOUT, |c| {
        c.machine(&mid).filter(|m| {
            m.routes
                .iter()
                .any(|r| r.hub == 0 && r.hub_online && r.connection.as_str() == "online")
        })
    })
    .await
    .expect("HA lists D again");
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(cl.machine(&mid).unwrap().selected_hub, Some(1));
    assert!(v2.closed().is_none(), "{:?}", v2.closed());
    v2.type_text(&t2, "after-ha\r").await.unwrap();
    v2.wait_text(Some(t2.as_str()), "after-ha", TIMEOUT)
        .await
        .unwrap();
    assert_eq!(fake_views(&d).len(), 1);

    // HC goes away: the view ends with hub_disconnected and D moves to HA.
    let mut hc = hc;
    hc.kill();
    assert_eq!(wait_reopened(v2, 1).await, "hub_disconnected");
    assert_eq!(v2.hub(), 0, "reopened through HA");
    assert_eq!(v2.recoveries().count, 2);
    wait_fake_views(&d, 1);
    v2.type_text(&t2, "back-on-ha\r").await.unwrap();
    v2.wait_text(Some(t2.as_str()), "back-on-ha", TIMEOUT)
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_view_without_screens_parses_nothing_and_still_works() {
    let w = World::new();
    let a = w.source("A").start();
    let ha = w.hub("HA", &a, &[]).start();
    let am = a.machine_id();
    let cl = client(vec![ha.device("phone", "control")]);
    wait_machines(&cl, std::slice::from_ref(&am)).await;
    let cat = wait_catalog(&cl, &am, "catalog", |_| true).await;
    let tab = tab_by_label(&cat.state, "main", "run");
    let t = tab_terminals(&cat.state, &tab)[0].clone();
    let opts = yahui_client::ViewOptions {
        screens: false,
        ..Default::default()
    };
    let mid = MachineId::from(am.as_str());
    let mut v = cl
        .open_view_with(&mid, Target::Tab(tab), yahui_client::ViewSize::new(80, 24), light_theme(), TIMEOUT, opts)
        .await
        .unwrap();
    let (_, closed) = outputs_until(&mut v, "a full frame", |o| o.kind.as_str() == "full").await;
    assert!(closed.is_none(), "{closed:?}");
    v.bytes(&t, b"echo no-screen\r".to_vec()).await.unwrap();
    let seen = std::cell::RefCell::new(Vec::new());
    let (_, closed) = outputs_until(&mut v, "the echo", |o| {
        seen.borrow_mut().extend_from_slice(&o.data.0);
        String::from_utf8_lossy(&seen.borrow()).contains("no-screen")
    })
    .await;
    assert!(closed.is_none(), "{closed:?}");
    // Events were applied (members kept), but nothing was parsed.
    assert_eq!(v.members().len(), 1);
    assert!(v.screens().is_empty());
    // The stream helpers that encode from a screen's modes are refused.
    let e = v.type_text(&t, "x").await.unwrap_err();
    assert!(matches!(e, ViewError::Invalid(_)), "{e}");
    assert!(v.close().await.unwrap());
}
