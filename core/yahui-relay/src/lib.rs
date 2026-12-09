//! The relay transport (step 3, docs/02-gateway/02.08-relay.md).
//!
//! A relay splices WebSocket byte streams between a device and a machine
//! that cannot reach each other directly. Inside runs the same mutual-TLS
//! channel as on every other route, so the relay forwards ciphertext only.
//!
//! - [`client`]: a machine's listener ([`client::listen`]), a device's
//!   session ([`client::dial`]), `relay check`, credentials and relay ids.
//! - [`pairing`]: the one-time pairing rendezvous (derivations from the
//!   pairing code; [`client::listen_pairing`], [`client::dial_pairing`]).
//! - [`stream`]: the byte stream over a relayed WebSocket, with write
//!   coalescing (fewer relay messages) and a heartbeat.
//! - [`serve`] (feature `server`): the self-hosted relay
//!   (`yahui-gateway relay serve`), behaviour-compatible with the Worker.
//! - `server` (feature `test-server`, hidden): the test relay, [`serve`] in
//!   process or `relay serve` as a process (`YAHUI_TEST_RELAY_SERVE`).

pub mod client;
pub mod pairing;
pub mod stream;

#[cfg(feature = "server")]
pub mod serve;

#[cfg(feature = "test-server")]
#[doc(hidden)]
pub mod server;

pub use client::{
    address, check, dial, dial_pairing, is_relay_id, listen, listen_pairing, new_relay_id,
    new_token, parse_address, token_sha256, CheckReport, ListenState, PairingListenState,
    RelayConfig, RelayError, PROTOCOL,
};
pub use stream::{Batching, Leg, WsStream};

#[cfg(all(test, feature = "test-server"))]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    async fn relay() -> (server::TestRelay, RelayConfig) {
        let token = new_token();
        let r =
            server::TestRelay::start("127.0.0.1:0".parse().unwrap(), vec![token_sha256(&token)])
                .await
                .unwrap();
        let cfg = RelayConfig {
            url: r.url(),
            token,
        };
        (r, cfg)
    }

    /// A listener whose sessions echo what they read.
    fn echo_listener(
        cfg: RelayConfig,
        id: String,
    ) -> (
        tokio::sync::watch::Receiver<ListenState>,
        tokio::sync::watch::Sender<bool>,
    ) {
        let (st_tx, st_rx) = tokio::sync::watch::channel(ListenState::Off);
        let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
        tokio::spawn(listen(
            cfg,
            id,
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
            stop_rx,
        ));
        (st_rx, stop_tx)
    }

    async fn wait_connected(st: &mut tokio::sync::watch::Receiver<ListenState>) {
        tokio::time::timeout(
            Duration::from_secs(10),
            st.wait_for(|s| *s == ListenState::Connected),
        )
        .await
        .unwrap()
        .unwrap();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_session_carries_bytes_and_small_writes_are_coalesced() {
        let (r, cfg) = relay().await;
        let id = new_relay_id();
        let (mut st, _stop) = echo_listener(cfg.clone(), id.clone());
        wait_connected(&mut st).await;
        let mut s = dial(&cfg, &id, Batching::default()).await.unwrap();
        // 200 writes of 10 bytes within one batching window: a few messages.
        for i in 0..200u8 {
            s.write_all(&[i; 10]).await.unwrap();
        }
        let mut got = vec![0u8; 2000];
        tokio::time::timeout(Duration::from_secs(5), s.read_exact(&mut got))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&got[..10], &[0u8; 10]);
        assert_eq!(&got[1990..], &[199u8; 10]);
        let out = s.stats.messages_out.load(Ordering::Relaxed);
        assert!(out <= 5, "coalesced into {out} messages");
        assert_eq!(s.stats.bytes_out.load(Ordering::Relaxed), 2000);
        assert_eq!(s.stats.bytes_in.load(Ordering::Relaxed), 2000);
        // A large write is split at the message bound.
        let big = vec![7u8; 200 * 1024];
        s.write_all(&big).await.unwrap();
        let mut back = vec![0u8; big.len()];
        tokio::time::timeout(Duration::from_secs(5), s.read_exact(&mut back))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(back, big);
        let max = r.seen().frames.iter().map(Vec::len).max().unwrap();
        assert!(max <= 64 * 1024, "no message over the bound: {max}");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_wrong_or_absent_credential_and_an_unknown_machine_are_refused() {
        let (r, cfg) = relay().await;
        let id = new_relay_id();
        let bad = RelayConfig {
            url: cfg.url.clone(),
            token: new_token(),
        };
        assert_eq!(
            dial(&bad, &id, Batching::default()).await.err(),
            Some(RelayError::Unauthorized)
        );
        let empty = RelayConfig {
            url: cfg.url.clone(),
            token: String::new(),
        };
        assert_eq!(
            dial(&empty, &id, Batching::default()).await.err(),
            Some(RelayError::Unauthorized)
        );
        assert_eq!(
            dial(&cfg, &id, Batching::default()).await.err(),
            Some(RelayError::NotListening)
        );
        assert!(r.seen().refused >= 3);
        // A listener with a wrong credential says so.
        let (mut st, _stop) = echo_listener(bad, id);
        tokio::time::timeout(
            Duration::from_secs(5),
            st.wait_for(|s| *s == ListenState::Failed(RelayError::Unauthorized)),
        )
        .await
        .unwrap()
        .unwrap();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_listener_comes_back_after_a_relay_restart() {
        let (r, cfg) = relay().await;
        let addr = r.addr;
        let hashes = vec![token_sha256(&cfg.token)];
        let id = new_relay_id();
        let (mut st, _stop) = echo_listener(cfg.clone(), id.clone());
        wait_connected(&mut st).await;
        r.stop();
        drop(r);
        tokio::time::timeout(
            Duration::from_secs(10),
            st.wait_for(|s| *s != ListenState::Connected),
        )
        .await
        .unwrap()
        .unwrap();
        let _r2 = server::TestRelay::start(addr, hashes).await.unwrap();
        wait_connected(&mut st).await;
        let mut s = dial(&cfg, &id, Batching::default()).await.unwrap();
        s.write_all(b"again").await.unwrap();
        let mut b = [0u8; 5];
        tokio::time::timeout(Duration::from_secs(5), s.read_exact(&mut b))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&b, b"again");
    }

    /// Two users on one relay (in process, or `relay serve` with its users
    /// file rewritten): neither reaches the other's machines; disabling a
    /// user closes its listener at once, which then backs off.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn two_users_stay_apart_and_a_disabled_one_is_cut_off() {
        let (r, alice) = relay().await;
        let bob = RelayConfig {
            url: alice.url.clone(),
            token: new_token(),
        };
        let file = |bob_on: &str| {
            format!(
                "{}\non  2026-12-02  {}  Alice\n{bob_on} 2026-12-02  {}  Bob\n",
                serve::USERS_HEADER,
                token_sha256(&alice.token),
                token_sha256(&bob.token)
            )
        };
        r.set_users_file(&file("on"));
        let (ida, idb) = (new_relay_id(), new_relay_id());
        let (mut sa, _stop_a) = echo_listener(alice.clone(), ida.clone());
        let (mut sb, _stop_b) = echo_listener(bob.clone(), idb.clone());
        wait_connected(&mut sa).await;
        wait_connected(&mut sb).await;
        // Each reaches its own machine only; the other's id is "not there".
        let mut s = dial(&bob, &idb, Batching::default()).await.unwrap();
        s.write_all(b"bob").await.unwrap();
        let mut b = [0u8; 3];
        tokio::time::timeout(Duration::from_secs(5), s.read_exact(&mut b))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&b, b"bob");
        for (cfg, id) in [(&bob, &ida), (&alice, &idb)] {
            assert_eq!(
                dial(cfg, id, Batching::default()).await.err(),
                Some(RelayError::NotListening)
            );
        }
        // Bob disabled: his listener and session are closed at once.
        r.set_users_file(&file("off"));
        tokio::time::timeout(
            Duration::from_secs(5),
            sb.wait_for(|s| *s == ListenState::Failed(RelayError::Unauthorized)),
        )
        .await
        .expect("cut off and refused")
        .unwrap();
        let mut rest = Vec::new();
        let _ = tokio::time::timeout(Duration::from_secs(5), s.read_to_end(&mut rest)).await;
        assert_eq!(*sa.borrow(), ListenState::Connected, "Alice stays");
        assert!(dial(&alice, &ida, Batching::default()).await.is_ok());
    }

    #[test]
    fn addresses_and_ids() {
        let id = new_relay_id();
        assert!(is_relay_id(&id));
        assert!(!is_relay_id("laptop"));
        let a = address("https://r.example.invalid", &id);
        assert_eq!(
            parse_address(&a),
            Some(("https://r.example.invalid", id.as_str()))
        );
        assert_eq!(new_token().len(), 43);
        assert_eq!(token_sha256("x").len(), 64);
        assert!(!format!(
            "{:?}",
            RelayConfig {
                url: "u".into(),
                token: "secret-token".into()
            }
        )
        .contains("secret-token"));
    }
}
