//! The client library's view input queue and self-healing views through a
//! real hub and a fake source: inputs in
//! call order with one pipelined writer, failures reported by item, bounded
//! and never late, coalescing resizes; a view that keeps overflowing is
//! reopened at a bounded pace and ends on the right screen.

mod common;

use common::*;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use yahui_client::{NotReady, Target, View, ViewError, ViewEvent, ViewOptions, ViewSize};
use yahui_protocol::terminal::{Base64Bytes, TerminalSize, TerminalViewInput};
use yahui_protocol::{MachineId, TerminalId};

fn bytes(s: &str) -> TerminalViewInput {
    TerminalViewInput::Bytes {
        data: Base64Bytes(s.as_bytes().to_vec()),
    }
}

fn focus(f: bool) -> TerminalViewInput {
    TerminalViewInput::Focus { focused: f }
}

/// The inputs the fake source received on its only view of `session`.
fn inputs(a: &Src) -> Vec<Value> {
    let fv = fake_views(a);
    assert_eq!(fv.len(), 1, "{fv:?}");
    a.call("fake.view_inputs", json!({"view_id": fv[0]["view_id"]}))
        .as_array()
        .unwrap()
        .clone()
}

fn texts(v: &[Value]) -> Vec<String> {
    v.iter()
        .filter_map(|i| i["text"].as_str().map(str::to_owned))
        .collect()
}

/// Every `InputFailed` among the events taken now.
fn failures(v: &mut View) -> Vec<(u64, ViewError)> {
    v.drain()
        .into_iter()
        .filter_map(|e| match e {
            ViewEvent::InputFailed { item, error } => Some((item, error)),
            _ => None,
        })
        .collect()
}

/// Takes events until `n` input failures were reported.
async fn wait_failures(v: &mut View, n: usize) -> Vec<(u64, ViewError)> {
    let deadline = Instant::now() + TIMEOUT;
    let mut all = Vec::new();
    while all.len() < n {
        assert!(Instant::now() < deadline, "only {all:?}");
        all.extend(failures(v));
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    all
}

async fn stream_view(cl: &yahui_client::Client, am: &str) -> (View, TerminalId) {
    let (mut v, terms) = open_tab(cl, am, "main", "run").await;
    let t = terms[0].clone();
    v.wait_ready(t.as_str(), TIMEOUT).await.unwrap();
    (v, t)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn enqueued_inputs_keep_the_call_order_across_tasks() {
    let w = World::new();
    let a = w.source("A").start();
    let ha = w.hub("HA", &a, &[]).start();
    let am = a.machine_id();
    let cl = client(vec![ha.device("phone", "control")]);
    wait_machines(&cl, std::slice::from_ref(&am)).await;
    let (_v, t) = stream_view(&cl, &am).await;
    let inp = _v.inputs();

    // Four tasks type; the order of their calls is fixed by a lock around
    // "take the next number, enqueue it". No call awaits anything.
    let next = Arc::new(Mutex::new(0u32));
    let mut tasks = Vec::new();
    for _ in 0..4 {
        let (inp, next, t) = (inp.clone(), next.clone(), t.clone());
        tasks.push(tokio::spawn(async move {
            for _ in 0..15 {
                {
                    let mut n = next.lock().unwrap();
                    inp.enqueue(Some(&t), bytes(&format!("<{}>", *n))).unwrap();
                    *n += 1;
                }
                tokio::task::yield_now().await;
            }
        }));
    }
    for t in tasks {
        t.await.unwrap();
    }
    let want: Vec<String> = (0..60).map(|i| format!("<{i}>")).collect();
    let got = wait_sync("60 inputs at the source", || {
        let got = texts(&inputs(&a));
        (got.len() >= 60).then_some(got)
    });
    assert_eq!(got, want);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn failures_are_reported_by_item_and_never_resent() {
    let w = World::new();
    let a = w.source("A").start();
    let ha = w.hub("HA", &a, &[]).start();
    let am = a.machine_id();
    let cl = client(vec![ha.device("phone", "control")]);
    wait_machines(&cl, std::slice::from_ref(&am)).await;
    let (mut v, t) = stream_view(&cl, &am).await;
    let vid = fake_views(&a)[0]["view_id"].as_str().unwrap().to_owned();
    let conn = cl.hub_connection(0).unwrap();

    // (1) A refusal after admission (the seq is consumed): the inputs
    // already sent behind it are applied; only the failed one is reported.
    // Answers are held back (paused reading) so all three are in flight.
    a.call(
        "fake.view_input_fail",
        json!({"view_id": vid, "reason": "not_ready"}),
    );
    conn.pause_reading(true);
    let x = v.enqueue(Some(&t), bytes("x")).unwrap();
    let y = v.enqueue(Some(&t), bytes("y")).unwrap();
    let z = v.enqueue(Some(&t), bytes("z")).unwrap();
    assert!(x < y && y < z);
    wait_sync("y and z at the source", || {
        (texts(&inputs(&a)) == ["y", "z"]).then_some(())
    });
    conn.pause_reading(false);
    // Inputs queued while a failure is settled are not sent, so wait for
    // the report before typing on.
    let mut f = wait_failures(&mut v, 1).await;
    v.bytes(&t, b"1".to_vec()).await.unwrap();
    f.extend(failures(&mut v));
    assert_eq!(f.len(), 1, "{f:?}");
    assert_eq!(f[0].0, x);
    assert!(
        matches!(
            f[0].1,
            ViewError::NotReady {
                reason: NotReady::Reconnecting,
                ..
            }
        ),
        "{:?}",
        f[0].1
    );
    assert_eq!(texts(&inputs(&a)), ["y", "z", "1"]);

    // (2) A refusal before admission (stale epoch: the seq is not
    // consumed): the input sent behind it is rejected by seq and reported
    // as not applied (`AfterFailure`), never resent.
    let before = v.next_input_seq();
    let old_epoch = v.source_epoch();
    conn.pause_reading(true);
    a.call("fake.view_reset", json!({"view_id": vid}));
    // The client has not read the reset: both carry the old epoch.
    let p = v.enqueue(None, focus(true)).unwrap();
    let q = v.enqueue(None, focus(false)).unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    conn.pause_reading(false);
    // The new epoch is known on receipt (no event is taken here).
    let deadline = Instant::now() + TIMEOUT;
    while v.source_epoch() == old_epoch {
        assert!(Instant::now() < deadline, "no new epoch");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let mut f = wait_failures(&mut v, 2).await;
    v.focus(true).await.unwrap();
    f.extend(failures(&mut v));
    assert_eq!(f.len(), 2, "{f:?}");
    assert_eq!(f[0].0, p);
    assert_eq!(
        f[0].1.code().as_deref(),
        Some("target_stale"),
        "{:?}",
        f[0].1
    );
    assert_eq!(f[1].0, q);
    assert!(
        matches!(
            f[1].1,
            ViewError::NotReady {
                reason: NotReady::AfterFailure,
                ..
            }
        ),
        "{:?}",
        f[1].1
    );
    // Only the last focus reached the source; the seq realigned.
    let foc: Vec<Value> = inputs(&a)
        .into_iter()
        .filter(|i| i["type"] == "focus")
        .collect();
    assert_eq!(foc, [json!({"type": "focus", "focused": true})]);
    assert_eq!(v.next_input_seq(), before + 1);

    // (3) After a refusal whose seq use is unknown, the next input goes
    // alone and is realigned once (the old single-send rule).
    a.call(
        "fake.view_input_fail",
        json!({"view_id": vid, "reason": "not_ready"}),
    );
    let e = v.bytes(&t, b"2".to_vec()).await.unwrap_err();
    assert!(matches!(e, ViewError::NotReady { .. }), "{e}");
    v.bytes(&t, b"3".to_vec()).await.unwrap();
    assert_eq!(texts(&inputs(&a)), ["y", "z", "1", "3"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn input_does_not_pile_up_while_the_link_stalls() {
    let w = World::new();
    let a = w.source("A").start();
    let ha = w.hub("HA", &a, &[]).start();
    let am = a.machine_id();
    let cl = client(vec![ha.device("phone", "control")]);
    wait_machines(&cl, std::slice::from_ref(&am)).await;
    let (mut v, t) = stream_view(&cl, &am).await;
    let conn = cl.hub_connection(0).unwrap();

    // No answers come back: at most 16 inputs are in flight and 64 wait.
    conn.pause_reading(true);
    tokio::time::sleep(Duration::from_millis(100)).await;
    let mut accepted = Vec::new();
    let mut refused = 0;
    for i in 0..100 {
        match v.enqueue(Some(&t), bytes(&format!("<{i}>"))) {
            Ok(id) => accepted.push((id, format!("<{i}>"))),
            Err(ViewError::NotReady {
                reason: NotReady::Backlog,
                ..
            }) => refused += 1,
            Err(e) => panic!("{e}"),
        }
    }
    assert!(
        (64..=80).contains(&accepted.len()),
        "{} accepted",
        accepted.len()
    );
    assert_eq!(accepted.len() + refused, 100);
    // In flight: written to the source and applied there (≤ 16).
    let sent = wait_sync("the in-flight window at the source", || {
        let s = texts(&inputs(&a));
        (!s.is_empty()).then_some(s)
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    let sent_now = texts(&inputs(&a));
    // 16 in flight; a reader already waiting on the socket when the pause
    // was set still takes one more frame (one answer), freeing one slot.
    assert!(sent_now.len() <= 17, "{} in flight", sent_now.len());
    assert!(sent_now.len() >= sent.len());
    // The waiting ones are refused after 2 s, never sent late.
    tokio::time::sleep(Duration::from_millis(2300)).await;
    let f = failures(&mut v);
    conn.pause_reading(false);
    v.bytes(&t, b"after".to_vec()).await.unwrap();
    let f2 = failures(&mut v);
    let failed: Vec<u64> = f.iter().chain(f2.iter()).map(|(i, _)| *i).collect();
    assert!(f.iter().chain(f2.iter()).all(|(_, e)| matches!(
        e,
        ViewError::NotReady {
            reason: NotReady::Backlog,
            ..
        }
    )));
    let got = texts(&inputs(&a));
    let n = got.len() - 1;
    assert_eq!(got[n], "after");
    // The source got exactly the first n accepted inputs, in order; every
    // other accepted one was reported.
    let first: Vec<String> = accepted[..n].iter().map(|(_, s)| s.clone()).collect();
    assert_eq!(got[..n], first[..]);
    let rest: Vec<u64> = accepted[n..].iter().map(|(i, _)| *i).collect();
    assert_eq!(failed, rest);
}

/// A resize waiting to be sent takes the newest view size and, per
/// terminal, the newest own size of both (a terminal keeps the last size
/// given for it, so the merged one is the same as both in order).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_resize_waiting_to_be_sent_takes_the_newest_size() {
    let w = World::new();
    let a = w.source("A").start();
    let ha = w.hub("HA", &a, &[]).start();
    let am = a.machine_id();
    let cl = client(vec![ha.device("phone", "control")]);
    wait_machines(&cl, std::slice::from_ref(&am)).await;
    let (v, t) = stream_view(&cl, &am).await;
    assert!(v.terminal_sizes_supported());
    let conn = cl.hub_connection(0).unwrap();
    conn.pause_reading(true);
    // Fill the in-flight window, so the resizes wait in the queue.
    for i in 0..16 {
        v.enqueue(None, focus(i % 2 == 0)).unwrap();
    }
    let size = |id: &TerminalId, cols, rows| TerminalSize {
        terminal_id: id.clone(),
        cols,
        rows,
    };
    let r1 = v
        .enqueue(
            None,
            TerminalViewInput::Resize {
                cols: 100,
                rows: 30,
                terminals: vec![size(&t, 50, 30)],
            },
        )
        .unwrap();
    // Names only a terminal that is not in the view: `t` keeps 50x30.
    let r2 = v
        .enqueue(
            None,
            TerminalViewInput::Resize {
                cols: 120,
                rows: 40,
                terminals: vec![size(&TerminalId::from("term-9"), 60, 40)],
            },
        )
        .unwrap();
    assert_eq!(r1, r2, "coalesced into one item");
    assert_eq!(v.size(), (120, 40));
    conn.pause_reading(false);
    v.focus(true).await.unwrap();
    let resizes: Vec<Value> = inputs(&a)
        .into_iter()
        .filter(|i| i["type"] == "resize")
        .collect();
    assert_eq!(resizes.len(), 1, "{resizes:?}");
    assert_eq!((&resizes[0]["cols"], &resizes[0]["rows"]), (&json!(120), &json!(40)));
    // The source skips the terminal that is not in the view.
    let sized = resizes[0]["terminals"].as_array().unwrap();
    assert_eq!(sized.len(), 1, "{resizes:?}");
    assert_eq!((&sized[0]["cols"], &sized[0]["rows"]), (&json!(50), &json!(30)));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_view_that_keeps_overflowing_is_reopened_at_a_bounded_pace() {
    let w = World::new();
    let a = w.source("A").start();
    let ha = w.hub("HA", &a, &[]).start();
    let am = a.machine_id();
    let cl = client(vec![ha.device("phone", "control")]);
    wait_machines(&cl, std::slice::from_ref(&am)).await;
    let cat = wait_catalog(&cl, &am, "catalog", |_| true).await;
    let tab = tab_by_label(&cat.state, "main", "run");
    let t = tab_terminals(&cat.state, &tab)[0].clone();
    // A tiny bound: almost every burst overflows this client's queue.
    let opts = ViewOptions {
        max_queued_bytes: 4096,
        ..ViewOptions::default()
    };
    let mut v = cl
        .open_view_with(
            &MachineId::from(am.as_str()),
            Target::Tab(tab),
            ViewSize::new(80, 24),
            light_theme(),
            TIMEOUT,
            opts,
        )
        .await
        .unwrap();
    v.wait_ready(t.as_str(), TIMEOUT).await.unwrap();
    // A second, normal view of the tab: the fake source stops a flood when
    // nobody watches, which would happen while the first view reopens.
    let (mut other, _) = open_tab(&cl, &am, "main", "run").await;
    let r = a.call(
        "fake.flood",
        json!({"session": "main", "terminal_id": "term-3", "count": 1500, "size": 2000,
               "marker": "flood", "every_ms": 2}),
    );
    let flood = r["flood_id"].clone();
    // A slow consumer: takes events every 150 ms while the flood runs.
    let started = Instant::now();
    loop {
        tokio::time::sleep(Duration::from_millis(150)).await;
        for e in v.drain() {
            if let ViewEvent::Closed { code, message } = e {
                panic!("closed: {code}: {message}");
            }
        }
        other.drain();
        let st = a.call("fake.flood_status", json!({"flood_id": flood}));
        if st["done"] == true {
            break;
        }
        assert!(started.elapsed() < Duration::from_secs(60));
    }
    let took = started.elapsed();
    let r = v.recoveries();
    eprintln!("{} reopens in {took:?}", r.count);
    assert!(r.count >= 1, "the bound was never hit");
    assert_eq!(r.last_reason.as_deref(), Some("event_overflow"));
    // Paced: 0, 250 ms, 500 ms, 1 s, 2 s, 4 s, 4 s … between reopens.
    let bound = 6 + took.as_secs() / 4;
    assert!(r.count <= bound, "{} reopens in {took:?}", r.count);
    // The view continues and shows the final screen.
    v.wait_text(Some(t.as_str()), "flood-1499", TIMEOUT)
        .await
        .unwrap();
    assert!(v.closed().is_none());
    wait_fake_views(&a, 2);
    other.drain();
    assert_eq!(other.recoveries().count, 0);
}
