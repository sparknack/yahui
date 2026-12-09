//! The Rust side against the real Worker (relay/cloudflare) run locally by
//! workerd: `relay/cloudflare/test-local.sh` starts it and sets
//! YAHUI_TEST_WORKER_URL and YAHUI_TEST_WORKER_TOKEN. Skipped without them.

use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use yahui_relay::*;

fn worker() -> Option<RelayConfig> {
    Some(RelayConfig {
        url: std::env::var("YAHUI_TEST_WORKER_URL").ok()?,
        token: std::env::var("YAHUI_TEST_WORKER_TOKEN").ok()?,
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_worker_splices_a_session_and_refuses_strangers() {
    let Some(cfg) = worker() else {
        eprintln!("skipped: no local Worker (relay/cloudflare/test-local.sh)");
        return;
    };
    // `relay check`.
    let r = check(&cfg).await.unwrap();
    assert_eq!(r.protocol, 1);
    assert!(r.credential_accepted);
    let wrong = RelayConfig {
        url: cfg.url.clone(),
        token: new_token(),
    };
    assert!(!check(&wrong).await.unwrap().credential_accepted);
    let id = new_relay_id();
    assert_eq!(
        dial(&wrong, &id, Batching::default()).await.err(),
        Some(RelayError::Unauthorized)
    );
    assert_eq!(
        dial(&cfg, &id, Batching::default()).await.err(),
        Some(RelayError::NotListening)
    );

    // A listener that echoes.
    let (st_tx, mut st) = tokio::sync::watch::channel(ListenState::Off);
    let (_stop_tx, stop) = tokio::sync::watch::channel(false);
    tokio::spawn(listen(
        cfg.clone(),
        id.clone(),
        "test".into(),
        Batching::default(),
        |mut s: WsStream| {
            tokio::spawn(async move {
                let mut b = vec![0u8; 65536];
                while let Ok(n) = s.read(&mut b).await {
                    if n == 0 || s.write_all(&b[..n]).await.is_err() {
                        break;
                    }
                }
            });
        },
        st_tx,
        stop,
    ));
    tokio::time::timeout(
        Duration::from_secs(10),
        st.wait_for(|s| *s == ListenState::Connected),
    )
    .await
    .unwrap()
    .unwrap();
    for round in 0..2u8 {
        let mut s = dial(&cfg, &id, Batching::default()).await.unwrap();
        let msg = vec![round; 100 * 1024];
        s.write_all(&msg).await.unwrap();
        let mut back = vec![0u8; msg.len()];
        tokio::time::timeout(Duration::from_secs(10), s.read_exact(&mut back))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(back, msg);
    }
}
