//! How a relay listener's connection attempts are logged, read from the
//! log lines themselves.
//!
//! Alone in its own test binary, and the only test in it: tracing caches
//! whether each log site is wanted once per process. While a test's
//! subscriber (`set_default`, one thread) is the only one, a site first
//! reached on another thread, by another test that has no subscriber, is
//! cached as unwanted, and this test's subscriber never sees that line. In
//! the library's tests with the test relay (a workspace run) the
//! listener-restart test reaches the same warning first under load, and it
//! went missing. Here nothing else runs.

use futures_util::StreamExt;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::watch;
use yahui_relay::{listen, new_relay_id, Batching, ListenState, RelayConfig};

#[derive(Clone, Default)]
struct Lines(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Lines {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A relay that never answers three times (each attempt times out),
/// then accepts: one warning naming the relay and whose setting it is,
/// debug for the same failure again, one info line on recovery with
/// the failure count. Fails before: a warning per attempt, neither
/// relay nor whose in it.
#[tokio::test(start_paused = true)]
async fn a_relay_that_keeps_timing_out_warns_once_and_recovery_is_one_info_line() {
    let logs = Lines::default();
    let sink = logs.clone();
    let _guard = tracing::subscriber::set_default(
        tracing_subscriber::fmt()
            .with_ansi(false)
            .with_max_level(tracing::Level::DEBUG)
            .with_writer(move || sink.clone())
            .finish(),
    );
    let lis = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = lis.local_addr().unwrap();
    tokio::spawn(async move {
        // Accepted and never answered: the listener's attempt times out.
        let mut held = Vec::new();
        for _ in 0..3 {
            held.push(lis.accept().await.unwrap().0);
        }
        let (s, _) = lis.accept().await.unwrap();
        let mut ws = tokio_tungstenite::accept_async(s).await.unwrap();
        while let Some(Ok(_)) = ws.next().await {}
    });
    let (st_tx, st) = watch::channel(ListenState::Off);
    let (stop_tx, stop_rx) = watch::channel(false);
    tokio::spawn(listen(
        RelayConfig {
            url: format!("http://{addr}"),
            token: "credential-never-logged".into(),
        },
        new_relay_id(),
        "manager gw_a".into(),
        Batching::default(),
        |_| {},
        st_tx,
        stop_rx,
    ));
    // The paused clock would jump whenever the runtime waits, loopback
    // I/O included, and cut attempts short at random. This test never
    // lets the runtime wait: it moves the clock itself, a quarter
    // second at a time, and lets the I/O run in between.
    let settle = || async {
        for _ in 0..200 {
            tokio::task::yield_now().await;
        }
    };
    let mut steps = 0;
    while *st.borrow() != ListenState::Connected {
        steps += 1;
        assert!(steps < 4000, "never connected");
        tokio::time::advance(Duration::from_millis(250)).await;
        settle().await;
    }
    stop_tx.send(true).unwrap();
    while *st.borrow() != ListenState::Off {
        settle().await;
    }

    let text = String::from_utf8(logs.0.lock().unwrap().clone()).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    let count = |level: &str, msg: &str| {
        lines
            .iter()
            .filter(|l| l.contains(level) && l.contains(msg))
            .count()
    };
    assert_eq!(
        count(" WARN ", "relay listener could not connect"),
        1,
        "{text}"
    );
    assert_eq!(
        count(" WARN ", "relay listener still cannot connect"),
        0,
        "{text}"
    );
    assert_eq!(
        count("DEBUG ", "relay listener still cannot connect"),
        2,
        "{text}"
    );
    assert_eq!(
        count(" INFO ", "relay listener connected again"),
        1,
        "{text}"
    );
    let warn = lines
        .iter()
        .find(|l| l.contains("relay listener could not connect"))
        .unwrap();
    let back = lines
        .iter()
        .find(|l| l.contains("relay listener connected again"))
        .unwrap();
    for l in [warn, back] {
        assert!(l.contains(&format!("relay={addr}")), "{l}");
        assert!(l.contains("whose=\"manager gw_a\""), "{l}");
    }
    assert!(
        warn.contains("failures=1") && warn.contains("timed out"),
        "{warn}"
    );
    assert!(back.contains("failed_attempts=3"), "{back}");
    assert!(!text.contains("credential-never-logged"), "{text}");
}
