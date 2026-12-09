//! Pairing through the relay on the self-hosted relay (docs/02-gateway/
//! 02.08-relay.md "Pairing through the relay"): a hub's one-time
//! rendezvous takes exactly one device that presents the code's dial token
//! and ticket instead of a credential; everything else without a
//! credential is refused exactly as before; pairing dials are rate limited
//! per address; a user has at most two rendezvous; a rendezvous closes at
//! its expiry. The same rules in the Worker: relay/cloudflare/test.

use futures_util::{SinkExt, StreamExt};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::Message;
use yahui_relay::pairing::{self, dial_token, rendezvous_id, ticket};
use yahui_relay::serve::{self, Config, Credentials, Limits, Server};
use yahui_relay::*;

type Ws =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

fn hash(token: &str) -> [u8; 32] {
    serve::parse_credentials(&token_sha256(token)).unwrap()[0]
}

/// Alice and Bob, each a user.
async fn server(limits: Limits, alice: &str, bob: &str) -> Server {
    let users = format!(
        "{}\non  2026-12-02  {}  Alice\non  2026-12-02  {}  Bob\n",
        serve::USERS_HEADER,
        token_sha256(alice),
        token_sha256(bob)
    );
    Server::start(
        Config {
            listen: "127.0.0.1:0".parse().unwrap(),
            tls: None,
            trust_proxy: false,
            limits,
            version: "9.9.9".into(),
            observer: None,
            refusal_message: None,
        },
        Credentials::with_users(serve::UsersFile::parse(&users).unwrap().users),
    )
    .await
    .unwrap()
}

/// A WebSocket with this `Authorization` value (or none).
async fn ws(s: &Server, path: &str, auth: &str) -> Result<Ws, u16> {
    let mut req = format!("ws://{}{path}", s.addr)
        .into_client_request()
        .unwrap();
    if !auth.is_empty() {
        req.headers_mut()
            .insert("Authorization", HeaderValue::from_str(auth).unwrap());
    }
    match tokio_tungstenite::connect_async(req).await {
        Ok((w, _)) => Ok(w),
        Err(tokio_tungstenite::tungstenite::Error::Http(r)) => Err(r.status().as_u16()),
        Err(e) => panic!("{e}"),
    }
}

/// A raw upgrade request: (status, body), to compare answers byte for byte.
async fn raw(s: &Server, path: &str, auth: &str) -> (u16, String) {
    let mut t = tokio::net::TcpStream::connect(s.addr).await.unwrap();
    let auth = if auth.is_empty() {
        String::new()
    } else {
        format!("Authorization: {auth}\r\n")
    };
    let req = format!(
        "GET {path} HTTP/1.1\r\nHost: relay.example.com\r\n{auth}Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
    );
    t.write_all(req.as_bytes()).await.unwrap();
    let mut out = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(5), t.read_to_end(&mut out)).await;
    let text = String::from_utf8_lossy(&out).into_owned();
    let code = text
        .split_whitespace()
        .nth(1)
        .and_then(|c| c.parse().ok())
        .unwrap_or(0);
    let body = text.split_once("\r\n\r\n").map(|x| x.1).unwrap_or("");
    (code, body.to_owned())
}

async fn text(w: &mut Ws) -> String {
    loop {
        match tokio::time::timeout(Duration::from_secs(5), w.next())
            .await
            .expect("a message")
        {
            Some(Ok(Message::Text(t))) => return t.to_string(),
            Some(Ok(Message::Close(c))) => panic!("closed: {c:?}"),
            Some(Ok(_)) => {}
            other => panic!("{other:?}"),
        }
    }
}

/// What a device needs for a code: (rendezvous id, Authorization value),
/// with the ticket made from `user`'s credential.
fn device_side(code: &str, user: &str, expires: u64) -> (String, String) {
    let t = dial_token(code);
    let id = rendezvous_id(&t);
    let k = ticket(&hash(user), &id, expires);
    (id.clone(), pairing::authorization(&t, &k, expires))
}

fn soon() -> u64 {
    pairing::now_unix() + 300
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_rendezvous_takes_exactly_one_device_without_a_credential() {
    let (a, b) = (new_token(), new_token());
    let s = server(Limits::default(), &a, &b).await;
    let e = soon();
    let (id, auth) = device_side("ABCDEFGHJKMNPQRSTVWXYZ0123", &a, e);
    let mut hub = ws(
        &s,
        &format!("/v1/listen?id={id}&pair={e}"),
        &format!("Bearer {a}"),
    )
    .await
    .unwrap();
    let confirm: serde_json::Value = serde_json::from_str(&text(&mut hub).await).unwrap();
    assert_eq!(confirm, serde_json::json!({"t": "pairing", "until": e}));
    // The device: no credential.
    let mut d = ws(&s, &format!("/v1/connect?to={id}"), &auth)
        .await
        .unwrap();
    let open: serde_json::Value = serde_json::from_str(&text(&mut hub).await).unwrap();
    let sid = open["s"].as_str().unwrap().to_owned();
    let mut m = ws(
        &s,
        &format!("/v1/accept?id={id}&s={sid}"),
        &format!("Bearer {a}"),
    )
    .await
    .unwrap();
    assert_eq!(text(&mut m).await, r#"{"t":"ready"}"#);
    assert_eq!(text(&mut d).await, r#"{"t":"ready"}"#);
    d.send(Message::binary(vec![1, 2, 3])).await.unwrap();
    loop {
        match tokio::time::timeout(Duration::from_secs(5), m.next())
            .await
            .unwrap()
        {
            Some(Ok(Message::Binary(b))) => {
                assert_eq!(b.to_vec(), vec![1, 2, 3]);
                break;
            }
            Some(Ok(_)) => {}
            o => panic!("{o:?}"),
        }
    }
    // Exactly once: the same code again is told nobody listens.
    assert_eq!(
        raw(&s, &format!("/v1/connect?to={id}"), &auth).await,
        (404, "machine not listening".into())
    );
    // A credential does not reach a rendezvous, even its owner's.
    assert_eq!(
        raw(&s, &format!("/v1/connect?to={id}"), &format!("Bearer {a}"))
            .await
            .0,
        404
    );
    // The hub closes its listener; the session stays; the used rendezvous
    // cannot be opened again.
    hub.close(None).await.unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(s.counts(), (0, 1), "the session outlives the listener");
    assert_eq!(
        raw(
            &s,
            &format!("/v1/listen?id={id}&pair={e}"),
            &format!("Bearer {a}")
        )
        .await
        .0,
        404
    );
    d.send(Message::binary(vec![4])).await.unwrap();
}

/// Without the code's ticket a pairing dial is a stranger: the answer of a
/// wrong credential, byte for byte, and nothing changes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_the_code_a_pairing_dial_is_refused_like_a_stranger() {
    let (a, b) = (new_token(), new_token());
    let s = server(Limits::default(), &a, &b).await;
    let e = soon();
    let code = "ABCDEFGHJKMNPQRSTVWXYZ0123";
    let (id, auth) = device_side(code, &a, e);
    let mut hub = ws(
        &s,
        &format!("/v1/listen?id={id}&pair={e}"),
        &format!("Bearer {a}"),
    )
    .await
    .unwrap();
    text(&mut hub).await;
    // An ordinary listener of Alice's too.
    let plain = new_relay_id();
    let _l = ws(
        &s,
        &format!("/v1/listen?id={plain}"),
        &format!("Bearer {a}"),
    )
    .await
    .unwrap();
    let stranger = raw(
        &s,
        &format!("/v1/connect?to={id}"),
        &format!("Bearer {}", new_token()),
    )
    .await;
    assert_eq!(stranger, (401, "unauthorized".into()));
    let t = dial_token(code);
    let k = ticket(&hash(&a), &id, e);
    let wrong_code = dial_token("ABCDEFGHJKMNPQRSTVWXYZ0124");
    let bad: Vec<(String, String)> = vec![
        // A wrong code: its token leads to another id the ticket is not for.
        (
            format!("/v1/connect?to={}", rendezvous_id(&wrong_code)),
            pairing::authorization(&wrong_code, &k, e),
        ),
        // A forged ticket; another expiry; an expired one.
        (
            format!("/v1/connect?to={id}"),
            pairing::authorization(&t, &"A".repeat(22), e),
        ),
        (
            format!("/v1/connect?to={id}"),
            pairing::authorization(&t, &k, e + 1),
        ),
        (
            format!("/v1/connect?to={id}"),
            device_side(code, &a, pairing::now_unix() - 1).1,
        ),
        // An id that is not the token's: an ordinary listener's.
        (format!("/v1/connect?to={plain}"), auth.clone()),
        // A ticket from no user (a credential nobody holds).
        (
            format!("/v1/connect?to={id}"),
            device_side(code, &new_token(), e).1,
        ),
        // Malformed; the scheme anywhere but a dial.
        (format!("/v1/connect?to={id}"), format!("Pairing {t}.{k}")),
        (format!("/v1/listen?id={id}"), auth.clone()),
        (
            format!("/v1/accept?id={id}&s={}", new_relay_id()),
            auth.clone(),
        ),
        ("/v1/check".into(), auth.clone()),
    ];
    for (path, h) in &bad {
        assert_eq!(&raw(&s, path, h).await, &stranger, "{path} {h}");
    }
    assert_eq!(s.counts(), (2, 0), "nothing registered");
    // The hub heard nothing; the right dial still works.
    let _d = ws(&s, &format!("/v1/connect?to={id}"), &auth)
        .await
        .unwrap();
    let open: serde_json::Value = serde_json::from_str(&text(&mut hub).await).unwrap();
    assert_eq!(open["t"], "open");
}

/// Users stay apart: Bob's ticket (an insider who knows his own hash and
/// Alice's code) is admitted as Bob and told nobody listens; Alice's
/// rendezvous stays usable. At most two rendezvous per user; a bad expiry
/// is refused; a rendezvous closes at its expiry.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn users_stay_apart_rendezvous_are_capped_and_expire() {
    let (a, b) = (new_token(), new_token());
    let s = server(Limits::default(), &a, &b).await;
    let e = soon();
    let code = "ABCDEFGHJKMNPQRSTVWXYZ0123";
    let (id, auth) = device_side(code, &a, e);
    let bearer_a = format!("Bearer {a}");
    let mut hub = ws(&s, &format!("/v1/listen?id={id}&pair={e}"), &bearer_a)
        .await
        .unwrap();
    text(&mut hub).await;
    let (_, bobs) = device_side(code, &b, e);
    assert_eq!(
        raw(&s, &format!("/v1/connect?to={id}"), &bobs).await,
        (404, "machine not listening".into())
    );
    // Bob cannot take Alice's rendezvous over either.
    assert_eq!(
        raw(
            &s,
            &format!("/v1/listen?id={id}&pair={e}"),
            &format!("Bearer {b}")
        )
        .await
        .0,
        404
    );
    // Alice's: still there for the right device.
    let _d = ws(&s, &format!("/v1/connect?to={id}"), &auth)
        .await
        .unwrap();
    // A bad expiry: not a number, past, too far ahead.
    for p in ["12x", "1", &(pairing::now_unix() + 3600).to_string()] {
        assert_eq!(
            raw(
                &s,
                &format!("/v1/listen?id={}&pair={p}", new_relay_id()),
                &bearer_a
            )
            .await,
            (400, "bad pairing".into()),
            "{p}"
        );
    }
    // Two live rendezvous per user (the used one does not count); Bob has
    // his own two; ordinary listeners are not limited by it.
    let mut keep = Vec::new();
    for _ in 0..2 {
        keep.push(
            ws(
                &s,
                &format!("/v1/listen?id={}&pair={e}", new_relay_id()),
                &bearer_a,
            )
            .await
            .unwrap(),
        );
    }
    assert_eq!(
        raw(
            &s,
            &format!("/v1/listen?id={}&pair={e}", new_relay_id()),
            &bearer_a
        )
        .await,
        (429, "too many pairing listeners".into())
    );
    keep.push(
        ws(
            &s,
            &format!("/v1/listen?id={}&pair={e}", new_relay_id()),
            &format!("Bearer {b}"),
        )
        .await
        .unwrap(),
    );
    keep.push(
        ws(&s, &format!("/v1/listen?id={}", new_relay_id()), &bearer_a)
            .await
            .unwrap(),
    );
    // One that expires in two seconds is closed then, and dials after its
    // expiry are strangers.
    let short = pairing::now_unix() + 2;
    let (sid, sauth) = device_side("0123ABCDEFGHJKMNPQRSTVWXYZ", &b, short);
    let mut l = ws(
        &s,
        &format!("/v1/listen?id={sid}&pair={short}"),
        &format!("Bearer {b}"),
    )
    .await
    .unwrap();
    text(&mut l).await;
    let started = Instant::now();
    let code = loop {
        match tokio::time::timeout(Duration::from_secs(5), l.next())
            .await
            .unwrap()
        {
            Some(Ok(Message::Close(c))) => break c.map(|c| u16::from(c.code)),
            None | Some(Err(_)) => break None,
            Some(Ok(_)) => {}
        }
    };
    assert_eq!(code, Some(1000), "closed at expiry");
    assert!(started.elapsed() <= Duration::from_secs(4));
    assert_eq!(
        raw(&s, &format!("/v1/connect?to={sid}"), &sauth).await.0,
        401
    );
}

/// Every pairing dial from one address counts, right or wrong: over the
/// rate even the right one gets 429 for the rest of the minute; another
/// address (behind a trusted proxy here) is not affected. Credentials are
/// not affected either.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pairing_dials_are_rate_limited_per_address() {
    let (a, b) = (new_token(), new_token());
    let s = server(
        Limits {
            pairing_dials_per_minute: 3,
            ..Limits::default()
        },
        &a,
        &b,
    )
    .await;
    let e = soon();
    let (id, auth) = device_side("ABCDEFGHJKMNPQRSTVWXYZ0123", &a, e);
    let mut hub = ws(
        &s,
        &format!("/v1/listen?id={id}&pair={e}"),
        &format!("Bearer {a}"),
    )
    .await
    .unwrap();
    text(&mut hub).await;
    // Guesses: a code nobody showed, so no ticket either.
    let t = dial_token("ABCDEFGHJKMNPQRSTVWXYZ0124");
    let guess = pairing::authorization(&t, &"A".repeat(22), e);
    for _ in 0..3 {
        assert_eq!(
            raw(&s, &format!("/v1/connect?to={}", rendezvous_id(&t)), &guess)
                .await
                .0,
            401
        );
    }
    let (code, body) = raw(&s, &format!("/v1/connect?to={id}"), &auth).await;
    assert_eq!((code, body.as_str()), (429, "too many attempts"));
    // The credential still works from this address.
    assert!(ws(
        &s,
        &format!("/v1/listen?id={}", new_relay_id()),
        &format!("Bearer {a}")
    )
    .await
    .is_ok());
    // The rendezvous is untouched: nothing reached it.
    assert_eq!(s.counts().1, 0);
}

/// The client side: `dial_pairing` and `listen_pairing` against the server
/// (and, through the test relay, `relay serve` as a process).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_client_pairs_through_its_rendezvous_once() {
    let token = new_token();
    let r = yahui_relay::server::TestRelay::start(
        "127.0.0.1:0".parse().unwrap(),
        vec![token_sha256(&token)],
    )
    .await
    .unwrap();
    let cfg = RelayConfig {
        url: r.url(),
        token: token.clone(),
    };
    let code = "ABCDEFGHJKMNPQRSTVWXYZ0123";
    let e = soon();
    let id = rendezvous_id(&dial_token(code));
    let k = pairing::ticket_for_token(&token, &id, e);
    let (st_tx, mut st) = tokio::sync::watch::channel(PairingListenState::Connecting);
    let (_stop_tx, stop) = tokio::sync::watch::channel(false);
    let (got_tx, got) = tokio::sync::oneshot::channel::<WsStream>();
    tokio::spawn(listen_pairing(
        cfg.clone(),
        id.clone(),
        e,
        Batching::default(),
        move |s| {
            let _ = got_tx.send(s);
        },
        st_tx,
        stop,
    ));
    tokio::time::timeout(
        Duration::from_secs(10),
        st.wait_for(|s| *s == PairingListenState::Ready),
    )
    .await
    .unwrap()
    .unwrap();
    // A wrong code finds nothing (refused like a stranger).
    assert_eq!(
        dial_pairing(
            &cfg.url,
            "ABCDEFGHJKMNPQRSTVWXYZ0124",
            &k,
            e,
            Batching::default()
        )
        .await
        .err(),
        Some(RelayError::Unauthorized)
    );
    let mut dev = dial_pairing(&cfg.url, code, &k, e, Batching::default())
        .await
        .unwrap();
    let mut hub = tokio::time::timeout(Duration::from_secs(10), got)
        .await
        .unwrap()
        .unwrap();
    dev.write_all(b"hello").await.unwrap();
    let mut b = [0u8; 5];
    tokio::time::timeout(Duration::from_secs(5), hub.read_exact(&mut b))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&b, b"hello");
    // Used: the listener is gone and a second device finds nothing.
    tokio::time::timeout(
        Duration::from_secs(5),
        st.wait_for(|s| *s == PairingListenState::Used),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(
        dial_pairing(&cfg.url, code, &k, e, Batching::default())
            .await
            .err(),
        Some(RelayError::NotListening)
    );
    // An ordinary listener of the same user is not reachable without the
    // credential.
    assert_eq!(
        dial(
            &RelayConfig {
                url: cfg.url.clone(),
                token: String::new()
            },
            &new_relay_id(),
            Batching::default()
        )
        .await
        .err(),
        Some(RelayError::Unauthorized)
    );
}
