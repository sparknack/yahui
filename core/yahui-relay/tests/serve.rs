//! The self-hosted relay (`yahui_relay::serve`, what `yahui-gateway relay
//! serve` runs): access control, the Worker's responses, sessions bound to
//! their listener, limits, timeouts, back-pressure, rate limit, reloads,
//! graceful shutdown. The protocol matrix (hubs, devices, files, git,
//! forward, attachments, rotation, restart) runs through the test relay,
//! which is this server in process or `relay serve` as a process
//! (`YAHUI_TEST_RELAY_SERVE`).

use futures_util::{SinkExt, StreamExt};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::Message;
use yahui_relay::serve::{self, Config, Credentials, Limits, Server};
use yahui_relay::*;

type Ws =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

fn hash(token: &str) -> [u8; 32] {
    serve::parse_credentials(&token_sha256(token)).unwrap()[0]
}

async fn server_with(limits: Limits, tokens: &[&str], trust_proxy: bool) -> Server {
    Server::start(
        Config {
            listen: "127.0.0.1:0".parse().unwrap(),
            tls: None,
            trust_proxy,
            limits,
            version: "9.9.9".into(),
            observer: None,
            refusal_message: None,
        },
        Credentials::new(tokens.iter().map(|t| hash(t)).collect()),
    )
    .await
    .unwrap()
}

/// One raw HTTP/1.1 request; (status, headers+body text).
async fn raw(server: &Server, req: &str) -> (u16, String) {
    let mut s = tokio::net::TcpStream::connect(server.addr).await.unwrap();
    s.write_all(req.as_bytes()).await.unwrap();
    let mut out = Vec::new();
    tokio::time::timeout(Duration::from_secs(5), s.read_to_end(&mut out))
        .await
        .unwrap()
        .unwrap();
    let t = String::from_utf8_lossy(&out).into_owned();
    let code = t
        .split_whitespace()
        .nth(1)
        .and_then(|c| c.parse().ok())
        .unwrap_or(0);
    (code, t)
}

async fn get(server: &Server, path: &str, extra: &str) -> (u16, String) {
    raw(
        server,
        &format!(
            "GET {path} HTTP/1.1\r\nHost: relay.example.com\r\n{extra}Connection: close\r\n\r\n"
        ),
    )
    .await
}

fn body(t: &str) -> &str {
    t.split_once("\r\n\r\n").map(|x| x.1).unwrap_or("")
}

async fn ws(server: &Server, path: &str, token: &str) -> Result<Ws, u16> {
    let mut req = format!("ws://{}{path}", server.addr)
        .into_client_request()
        .unwrap();
    if !token.is_empty() {
        req.headers_mut().insert(
            "Authorization",
            HeaderValue::from_str(&format!("Bearer {token}")).unwrap(),
        );
    }
    match tokio_tungstenite::connect_async(req).await {
        Ok((w, _)) => Ok(w),
        Err(tokio_tungstenite::tungstenite::Error::Http(r)) => Err(r.status().as_u16()),
        Err(e) => panic!("{e}"),
    }
}

/// The next text message (skipping nothing else).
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

async fn bin(w: &mut Ws) -> Vec<u8> {
    loop {
        match tokio::time::timeout(Duration::from_secs(5), w.next())
            .await
            .unwrap()
        {
            Some(Ok(Message::Binary(b))) => return b.to_vec(),
            Some(Ok(_)) => {}
            o => panic!("{o:?}"),
        }
    }
}

async fn closed(w: &mut Ws, within: Duration) -> Option<u16> {
    let deadline = Instant::now() + within;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match tokio::time::timeout(left, w.next()).await {
            Err(_) => panic!("not closed within {within:?}"),
            Ok(Some(Ok(Message::Close(c)))) => return c.map(|c| u16::from(c.code)),
            Ok(None) | Ok(Some(Err(_))) => return None,
            Ok(Some(Ok(_))) => {}
        }
    }
}

/// A listener on `id` and one spliced session: (listener, device, hub side).
async fn session(server: &Server, token: &str, id: &str) -> (Ws, Ws, Ws) {
    let mut l = ws(server, &format!("/v1/listen?id={id}"), token)
        .await
        .unwrap();
    let mut d = ws(server, &format!("/v1/connect?to={id}"), token)
        .await
        .unwrap();
    let open: serde_json::Value = serde_json::from_str(&text(&mut l).await).unwrap();
    assert_eq!(open["t"], "open");
    let s = open["s"].as_str().unwrap().to_owned();
    assert!(is_relay_id(&s));
    let mut m = ws(server, &format!("/v1/accept?id={id}&s={s}"), token)
        .await
        .unwrap();
    assert_eq!(text(&mut m).await, r#"{"t":"ready"}"#);
    assert_eq!(text(&mut d).await, r#"{"t":"ready"}"#);
    (l, d, m)
}

#[test]
fn credentials_files_and_constant_time_acceptance() {
    let (a, b) = (new_token(), new_token());
    let (ha, hb) = (token_sha256(&a), token_sha256(&b));
    // One per line, comma-separated, comments, upper case: all accepted.
    for text in [
        format!("{ha}\n{hb}\n"),
        format!("{ha},{hb}"),
        format!("# rotation\n{} , {hb}  # new\n\n", ha.to_uppercase()),
    ] {
        let h = serve::parse_credentials(&text).unwrap();
        assert_eq!(h.len(), 2, "{text}");
        let c = Credentials::new(h);
        assert!(c.accepts(&a) && c.accepts(&b));
        assert!(!c.accepts(&new_token()));
        assert!(!c.accepts(&ha), "the hash itself is no credential");
    }
    for bad in [
        "",
        "# nothing\n",
        "abc",
        &format!("{ha}\nnot-a-hash"),
        &ha[1..],
    ] {
        assert!(serve::parse_credentials(bad).is_err(), "{bad:?}");
    }
    let c = Credentials::new(vec![hash(&a)]);
    // The Worker's length bounds: no hashing of arbitrary input.
    assert!(!c.accepts("short"));
    assert!(!c.accepts(&"x".repeat(129)));
    assert!(!c.accepts(""));
    assert_eq!(serve::short_hash(&hash(&a)), ha[..8]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn strangers_get_nothing_and_change_nothing() {
    let t = new_token();
    let s = server_with(Limits::default(), &[&t], false).await;
    let auth = format!("Authorization: Bearer {t}\r\n");
    // Without the credential: /v1/… is 401 (what clients map to "refused"),
    // anything else a bare 404 with no product name.
    for p in ["/", "/index.html", "/v2/version", "/healthzz"] {
        let (c, r) = get(&s, p, "").await;
        assert_eq!(c, 404, "{p}");
        assert_eq!(body(&r), "", "{p}");
        let low = r.to_ascii_lowercase();
        assert!(!low.contains("server:") && !low.contains("yahui"), "{r}");
    }
    for p in ["/v1/version", "/v1/check", "/v1/listen", "/v1/anything"] {
        let (c, r) = get(&s, p, "").await;
        assert_eq!((c, body(&r)), (401, "unauthorized"), "{p}");
        assert!(!r.to_ascii_lowercase().contains("yahui"), "{r}");
    }
    // The credential only in the Authorization header (never the URL), as
    // a Bearer token.
    let (c, _) = get(&s, &format!("/v1/check?token={t}"), "").await;
    assert_eq!(c, 401);
    let (c, _) = get(&s, "/v1/check", &format!("Authorization: Basic {t}\r\n")).await;
    assert_eq!(c, 401);
    let (c, _) = get(&s, "/v1/check", &format!("X-Relay-Token: {t}\r\n")).await;
    assert_eq!(c, 401);
    // Health: this host only, not through a proxy.
    assert_eq!(get(&s, "/healthz", "").await.0, 200);
    assert_eq!(
        get(&s, "/healthz", "X-Forwarded-For: 203.0.113.9\r\n")
            .await
            .0,
        404
    );
    assert!(serve::health(&s.addr.to_string()).await);
    // WebSocket requests without the credential: refused, nothing registered.
    let id = new_relay_id();
    assert_eq!(
        ws(&s, &format!("/v1/listen?id={id}"), "").await.err(),
        Some(401)
    );
    assert_eq!(
        ws(&s, &format!("/v1/listen?id={id}"), &new_token())
            .await
            .err(),
        Some(401)
    );
    assert_eq!(s.counts(), (0, 0));
    // With it: the Worker's answers.
    let (c, r) = get(&s, "/v1/version", &auth).await;
    assert_eq!(c, 200);
    let v: serde_json::Value = serde_json::from_str(body(&r)).unwrap();
    assert_eq!(v["relay"], "yahui");
    assert_eq!(v["protocol"], 1);
    assert_eq!(v["version"], "9.9.9");
    assert_eq!(get(&s, "/v1/check", &auth).await.0, 204);
    // Not an open proxy: absolute URLs and CONNECT go nowhere.
    let (c, _) = raw(
        &s,
        "GET http://example.com/ HTTP/1.1\r\nHost: example.com\r\n\r\n",
    )
    .await;
    assert_eq!(c, 404);
    let (c, _) = raw(
        &s,
        "CONNECT example.com:443 HTTP/1.1\r\nHost: example.com:443\r\n\r\n",
    )
    .await;
    assert_eq!(c, 404);
    let (c, _) = raw(
        &s,
        &format!("CONNECT example.com:443 HTTP/1.1\r\nHost: example.com:443\r\n{auth}\r\n"),
    )
    .await;
    assert_eq!(c, 404);
    // A head too large is refused (431, or a reset when the rest of it
    // was still unread at close), and the server goes on.
    let mut c = tokio::net::TcpStream::connect(s.addr).await.unwrap();
    let _ = c
        .write_all(format!("GET /v1/check HTTP/1.1\r\nX-Junk: {}\r\n", "a".repeat(9000)).as_bytes())
        .await;
    let mut out = Vec::new();
    let r = tokio::time::timeout(Duration::from_secs(5), c.read_to_end(&mut out)).await;
    assert!(r.is_ok(), "closed, not hanging");
    assert!(out.is_empty() || out.starts_with(b"HTTP/1.1 431"));
    assert_eq!(get(&s, "/v1/check", &auth).await.0, 204);
}

/// The Worker's documented answers (relay/cloudflare/src/index.js, read
/// here, never called) and `relay serve`'s, case by case.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_worker_and_relay_serve_answer_alike() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../relay/cloudflare/src");
    let src = std::fs::read_to_string(dir.join("index.js")).unwrap()
        + &std::fs::read_to_string(dir.join("auth.js")).unwrap();
    // Each expected answer is what the Worker's source returns.
    let worker = |status: u16, text: &str| {
        let needle = if text.is_empty() {
            format!("new Response(null, {{ status: {status} }})")
        } else {
            format!("new Response(\"{text}\", {{ status: {status} }})")
        };
        assert!(src.contains(&needle), "the Worker answers {needle}");
        (status, text.to_owned())
    };
    assert!(src.contains("const PROTOCOL = 1;"));
    assert!(src.contains(r#"relay: "yahui", protocol: PROTOCOL, version: VERSION"#));
    assert!(
        src.contains(r#"h.startsWith("Bearer ")"#),
        "the Worker reads the header only"
    );
    assert!(src.contains("token.length < 32 || token.length > 128"));
    assert!(src.contains(r#"old.close(4000, "replaced")"#));
    assert!(src.contains(r#"JSON.stringify({ t: "open", s })"#));
    assert!(src.contains(r#"JSON.stringify({ t: "ready" })"#));
    assert!(src.contains(r#"new WebSocketRequestResponsePair("ping", "pong")"#));
    assert!(src.contains(r#"ID_RE = /^[0-9a-f]{32}$/"#));

    let t = new_token();
    let s = server_with(Limits::default(), &[&t], false).await;
    let auth = format!("Authorization: Bearer {t}\r\n");
    let up = "Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n";
    let id = new_relay_id();
    let cases: Vec<(String, String, (u16, String))> = vec![
        ("/v1/check".into(), auth.clone(), worker(204, "")),
        (
            "/v1/check".into(),
            String::new(),
            worker(401, "unauthorized"),
        ),
        (
            "/v1/check".into(),
            format!("Authorization: Bearer {}\r\n", new_token()),
            worker(401, "unauthorized"),
        ),
        (
            "/v1/check".into(),
            "Authorization: Bearer short\r\n".into(),
            worker(401, "unauthorized"),
        ),
        ("/v1/nothing".into(), auth.clone(), worker(404, "not found")),
        (
            format!("/v1/listen?id={id}"),
            auth.clone(),
            worker(426, "expected a WebSocket"),
        ),
        (
            "/v1/listen?id=machine".into(),
            format!("{auth}{up}"),
            worker(400, "bad relay id"),
        ),
        (
            "/v1/connect".into(),
            format!("{auth}{up}"),
            worker(400, "bad relay id"),
        ),
        (
            format!("/v1/connect?to={id}"),
            format!("{auth}{up}"),
            worker(404, "machine not listening"),
        ),
        (
            format!("/v1/accept?id={id}&s=x"),
            format!("{auth}{up}"),
            worker(400, "bad session"),
        ),
        (
            format!("/v1/accept?id={id}&s={}", new_relay_id()),
            format!("{auth}{up}"),
            worker(404, "no such session"),
        ),
        (
            format!("/v1/listen?id={id}"),
            up.into(),
            worker(401, "unauthorized"),
        ),
    ];
    for (path, headers, (status, text)) in cases {
        let (c, r) = get(&s, &path, &headers).await;
        assert_eq!((c, body(&r)), (status, text.as_str()), "{path} {headers:?}");
    }
    // The two deliberate differences (docs, "Self-hosted relay"): the
    // version only with the credential, other paths 404 without one.
    assert!(src.contains(r#"if (url.pathname === "/v1/version") {"#));
    assert_eq!(get(&s, "/v1/version", "").await.0, 401);
    assert_eq!(get(&s, "/", "").await.0, 404);
    // `relay check` reads both kinds the same way.
    let cfg = RelayConfig {
        url: format!("http://{}", s.addr),
        token: t.clone(),
    };
    let r = check(&cfg).await.unwrap();
    assert_eq!(
        (r.protocol, r.version.as_str(), r.credential_accepted),
        (1, "9.9.9", true)
    );
    let r = check(&RelayConfig {
        token: new_token(),
        ..cfg
    })
    .await
    .unwrap();
    assert!(!r.credential_accepted);
    assert_eq!(r.protocol, 0, "unknown without the credential");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_session_attaches_only_to_its_listener_once_and_closes_together() {
    let t = new_token();
    let s = server_with(Limits::default(), &[&t], false).await;
    let id = new_relay_id();
    let other = new_relay_id();
    let mut l = ws(&s, &format!("/v1/listen?id={id}"), &t).await.unwrap();
    let _l2 = ws(&s, &format!("/v1/listen?id={other}"), &t).await.unwrap();
    let mut d = ws(&s, &format!("/v1/connect?to={id}"), &t).await.unwrap();
    let open: serde_json::Value = serde_json::from_str(&text(&mut l).await).unwrap();
    let sid = open["s"].as_str().unwrap().to_owned();
    // Bytes before `ready` are dropped (no peer yet), as the Worker.
    d.send(Message::binary(b"early".to_vec())).await.unwrap();
    // Another listener's id, or another credential: no.
    assert_eq!(
        ws(&s, &format!("/v1/accept?id={other}&s={sid}"), &t)
            .await
            .err(),
        Some(404)
    );
    assert_eq!(
        ws(&s, &format!("/v1/accept?id={id}&s={sid}"), &new_token())
            .await
            .err(),
        Some(401)
    );
    let mut m = ws(&s, &format!("/v1/accept?id={id}&s={sid}"), &t)
        .await
        .unwrap();
    assert_eq!(text(&mut m).await, r#"{"t":"ready"}"#);
    assert_eq!(text(&mut d).await, r#"{"t":"ready"}"#);
    // Only once.
    assert_eq!(
        ws(&s, &format!("/v1/accept?id={id}&s={sid}"), &t)
            .await
            .err(),
        Some(404)
    );
    // Binary both ways, unchanged; `ping` answered `pong`.
    d.send(Message::binary(vec![1, 2, 3])).await.unwrap();
    m.send(Message::binary(vec![4, 5])).await.unwrap();
    assert_eq!(bin(&mut m).await, vec![1, 2, 3], "not `early`");
    assert_eq!(bin(&mut d).await, vec![4, 5]);
    d.send(Message::text("ping")).await.unwrap();
    assert_eq!(text(&mut d).await, "pong");
    assert_eq!(s.counts(), (2, 1));
    // The device leaves: the hub's side is closed too.
    d.close(None).await.unwrap();
    closed(&mut m, Duration::from_secs(5)).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(s.counts(), (2, 0));
    // A newer listener on the same id replaces the older (close 4000).
    let _l3 = ws(&s, &format!("/v1/listen?id={id}"), &t).await.unwrap();
    assert_eq!(closed(&mut l, Duration::from_secs(5)).await, Some(4000));
    assert_eq!(s.counts().0, 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn limits_refuse_with_503_without_harming_others() {
    let t = new_token();
    let lim = Limits {
        max_listeners: 2,
        max_sessions: 3,
        max_sessions_per_listener: 2,
        ..Limits::default()
    };
    let s = server_with(lim, &[&t], false).await;
    let (a, b) = (new_relay_id(), new_relay_id());
    let _la = ws(&s, &format!("/v1/listen?id={a}"), &t).await.unwrap();
    let _lb = ws(&s, &format!("/v1/listen?id={b}"), &t).await.unwrap();
    assert_eq!(
        ws(&s, &format!("/v1/listen?id={}", new_relay_id()), &t)
            .await
            .err(),
        Some(503)
    );
    // Replacing a listener is not a new one.
    let _la2 = ws(&s, &format!("/v1/listen?id={a}"), &t).await.unwrap();
    let mut keep = Vec::new();
    for _ in 0..2 {
        keep.push(ws(&s, &format!("/v1/connect?to={a}"), &t).await.unwrap());
    }
    assert_eq!(
        ws(&s, &format!("/v1/connect?to={a}"), &t).await.err(),
        Some(503)
    );
    keep.push(ws(&s, &format!("/v1/connect?to={b}"), &t).await.unwrap());
    assert_eq!(
        ws(&s, &format!("/v1/connect?to={b}"), &t).await.err(),
        Some(503),
        "total"
    );
    assert_eq!(s.counts(), (2, 3));
    // Clients map 503 to "over quota" (for a self-hosted relay the Mac
    // words it as "busy").
    assert_eq!(
        dial(
            &RelayConfig {
                url: format!("http://{}", s.addr),
                token: t.clone()
            },
            &a,
            Batching::default()
        )
        .await
        .err(),
        Some(RelayError::OverQuota(503))
    );
    // Connections: the cap drops the excess at once.
    let s2 = server_with(
        Limits {
            max_connections: 2,
            ..Limits::default()
        },
        &[&t],
        false,
    )
    .await;
    let _c1 = tokio::net::TcpStream::connect(s2.addr).await.unwrap();
    let _c2 = tokio::net::TcpStream::connect(s2.addr).await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    let mut c3 = tokio::net::TcpStream::connect(s2.addr).await.unwrap();
    let mut b = [0u8; 1];
    let n = tokio::time::timeout(Duration::from_secs(2), c3.read(&mut b))
        .await
        .unwrap();
    assert!(matches!(n, Ok(0) | Err(_)), "dropped");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn slow_heads_idle_sockets_and_unaccepted_sessions_are_closed() {
    let t = new_token();
    let lim = Limits {
        handshake_timeout: Duration::from_secs(1),
        idle_timeout: Duration::from_secs(1),
        accept_timeout: Duration::from_secs(1),
        max_handshakes_per_ip: 4,
        ..Limits::default()
    };
    let s = server_with(lim, &[&t], false).await;
    // Slowloris: a byte at a time never completes the head.
    let start = Instant::now();
    let mut c = tokio::net::TcpStream::connect(s.addr).await.unwrap();
    let mut b = [0u8; 64];
    let r = loop {
        if c.write_all(b"G").await.is_err() {
            break 0;
        }
        match tokio::time::timeout(Duration::from_millis(200), c.read(&mut b)).await {
            Ok(Ok(n)) => break n,
            Ok(Err(_)) => break 0,
            Err(_) => assert!(start.elapsed() < Duration::from_secs(4), "not cut"),
        }
    };
    assert_eq!(r, 0);
    assert!(start.elapsed() >= Duration::from_millis(900));
    // Connections in handshake per address: the fifth waits for nobody.
    let mut idle = Vec::new();
    for _ in 0..4 {
        idle.push(tokio::net::TcpStream::connect(s.addr).await.unwrap());
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    let mut fifth = tokio::net::TcpStream::connect(s.addr).await.unwrap();
    let n = tokio::time::timeout(Duration::from_millis(500), fifth.read(&mut b)).await;
    assert!(
        matches!(n, Ok(Ok(0)) | Ok(Err(_))),
        "dropped at once: {n:?}"
    );
    drop(idle);
    tokio::time::sleep(Duration::from_millis(1200)).await;
    // A silent socket is closed; one that pings stays.
    let id = new_relay_id();
    let mut quiet = ws(&s, &format!("/v1/listen?id={id}"), &t).await.unwrap();
    let start = Instant::now();
    closed(&mut quiet, Duration::from_secs(4)).await;
    assert!(start.elapsed() >= Duration::from_millis(900));
    let mut alive = ws(&s, &format!("/v1/listen?id={id}"), &t).await.unwrap();
    for _ in 0..8 {
        alive.send(Message::text("ping")).await.unwrap();
        assert_eq!(text(&mut alive).await, "pong");
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    // A session its hub never accepts is closed (not idle: the device pings).
    let s = server_with(
        Limits {
            accept_timeout: Duration::from_secs(1),
            ..Limits::default()
        },
        &[&t],
        false,
    )
    .await;
    let _l = ws(&s, &format!("/v1/listen?id={id}"), &t).await.unwrap();
    let mut d = ws(&s, &format!("/v1/connect?to={id}"), &t).await.unwrap();
    let start = Instant::now();
    d.send(Message::text("ping")).await.unwrap();
    assert_eq!(text(&mut d).await, "pong");
    assert_eq!(closed(&mut d, Duration::from_secs(4)).await, Some(1011));
    assert!(start.elapsed() >= Duration::from_millis(900));
    assert_eq!(s.counts(), (1, 0));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_reader_that_does_not_read_holds_the_writer_back() {
    let t = new_token();
    let lim = Limits {
        buffer_bytes: 256 * 1024,
        max_message: 128 * 1024,
        idle_timeout: Duration::from_secs(30),
        ..Limits::default()
    };
    let s = server_with(lim, &[&t], false).await;
    let (_l, mut d, mut m) = session(&s, &t, &new_relay_id()).await;
    // The device sends 64 MiB; the hub side reads nothing for a while.
    let total = 64usize << 20;
    let chunk = vec![7u8; 64 * 1024];
    let sent = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let sent2 = sent.clone();
    let writer = tokio::spawn(async move {
        let mut n = 0;
        while n < total {
            d.send(Message::binary(chunk.clone())).await.unwrap();
            n += chunk.len();
            sent2.store(n, std::sync::atomic::Ordering::Relaxed);
        }
        d
    });
    tokio::time::sleep(Duration::from_secs(2)).await;
    let stalled = sent.load(std::sync::atomic::Ordering::Relaxed);
    // The relay's queue (256 KiB) plus the sockets' kernel buffers on
    // both sides: far below what was offered.
    assert!(
        stalled < 40 << 20,
        "the writer was not held back: {stalled}"
    );
    // Reading resumes it; every byte arrives.
    let mut got = 0usize;
    while got < total {
        match tokio::time::timeout(Duration::from_secs(10), m.next())
            .await
            .unwrap()
        {
            Some(Ok(Message::Binary(b))) => {
                assert!(b.iter().all(|x| *x == 7));
                got += b.len();
            }
            Some(Ok(_)) => {}
            o => panic!("{o:?}"),
        }
    }
    assert_eq!(got, total);
    let _d = writer.await.unwrap();
    // A message over the limit closes the socket (no unbounded frame).
    let (_l, mut d, _m) = session(&s, &t, &new_relay_id()).await;
    let _ = d.send(Message::binary(vec![0u8; 200 * 1024])).await;
    closed(&mut d, Duration::from_secs(5)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn many_concurrent_sessions() {
    let t = new_token();
    let s = server_with(Limits::default(), &[&t], false).await;
    let cfg = RelayConfig {
        url: format!("http://{}", s.addr),
        token: t.clone(),
    };
    let id = new_relay_id();
    let (st_tx, mut st) = tokio::sync::watch::channel(ListenState::Off);
    let (_stop, stop_rx) = tokio::sync::watch::channel(false);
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
        stop_rx,
    ));
    tokio::time::timeout(
        Duration::from_secs(10),
        st.wait_for(|s| *s == ListenState::Connected),
    )
    .await
    .unwrap()
    .unwrap();
    let mut tasks = Vec::new();
    for i in 0..60u8 {
        let (cfg, id) = (cfg.clone(), id.clone());
        tasks.push(tokio::spawn(async move {
            let mut s = dial(&cfg, &id, Batching::default()).await.unwrap();
            let msg = vec![i; 100 * 1024];
            s.write_all(&msg).await.unwrap();
            let mut back = vec![0u8; msg.len()];
            tokio::time::timeout(Duration::from_secs(20), s.read_exact(&mut back))
                .await
                .unwrap()
                .unwrap();
            assert_eq!(back, msg);
        }));
    }
    for t in tasks {
        t.await.unwrap();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn refused_credentials_are_rate_limited_per_address_but_never_the_right_one() {
    let t = new_token();
    let lim = Limits {
        auth_failures_per_minute: 3,
        ..Limits::default()
    };
    let s = server_with(lim.clone(), &[&t], false).await;
    let wrong = format!("Authorization: Bearer {}\r\n", new_token());
    for _ in 0..3 {
        assert_eq!(get(&s, "/v1/check", &wrong).await.0, 401);
    }
    let (c, r) = get(&s, "/v1/check", &wrong).await;
    assert_eq!(c, 429);
    assert!(r.to_ascii_lowercase().contains("retry-after: 60"));
    // The owner's devices behind the same address still get in.
    let ok = format!("Authorization: Bearer {t}\r\n");
    assert_eq!(get(&s, "/v1/check", &ok).await.0, 204);
    // Behind a trusted proxy: the address is the proxy's last
    // X-Forwarded-For entry (a client cannot pick it).
    let p = server_with(lim, &[&t], true).await;
    let from = |ip: &str| format!("{wrong}X-Forwarded-For: 198.51.100.7, {ip}\r\n");
    for _ in 0..3 {
        assert_eq!(get(&p, "/v1/check", &from("203.0.113.1")).await.0, 401);
    }
    assert_eq!(get(&p, "/v1/check", &from("203.0.113.1")).await.0, 429);
    assert_eq!(get(&p, "/v1/check", &from("203.0.113.2")).await.0, 401);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shutdown_says_going_away() {
    let t = new_token();
    let s = server_with(Limits::default(), &[&t], false).await;
    let mut l = ws(&s, &format!("/v1/listen?id={}", new_relay_id()), &t)
        .await
        .unwrap();
    let addr = s.addr;
    let stop = tokio::spawn(s.shutdown(Duration::from_secs(3)));
    assert_eq!(closed(&mut l, Duration::from_secs(5)).await, Some(1001));
    stop.await.unwrap();
    assert!(
        tokio::net::TcpStream::connect(addr).await.is_err(),
        "no longer listening"
    );
}

fn free_port() -> std::net::SocketAddr {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_credentials_file_is_reloaded_and_required() {
    let dir = tempdir();
    let file = dir.join("credentials");
    let opts = |listen| serve::RunOptions {
        listen,
        credentials_file: file.clone(),
        tls_cert: None,
        tls_key: None,
        trust_proxy: false,
        limits: Limits::default(),
        version: "t".into(),
        reload_interval: Duration::from_millis(50),
        observer: None,
        refusal_message: None,
    };
    // None (missing, empty, not hashes): it does not start.
    assert!(serve::run(opts(free_port())).await.is_err());
    std::fs::write(&file, "\n# nothing yet\n").unwrap();
    assert!(serve::run(opts(free_port())).await.is_err());
    let (old, new) = (new_token(), new_token());
    std::fs::write(&file, token_sha256(&old)).unwrap();
    let addr = free_port();
    let task = tokio::spawn(serve::run(opts(addr)));
    let cfg = |t: &str| RelayConfig {
        url: format!("http://{addr}"),
        token: t.to_owned(),
    };
    let accepted = |t: String| {
        let c = cfg(&t);
        async move {
            check(&c)
                .await
                .map(|r| r.credential_accepted)
                .unwrap_or(false)
        }
    };
    let deadline = Instant::now() + Duration::from_secs(5);
    while !accepted(old.clone()).await {
        assert!(Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(!accepted(new.clone()).await);
    // A listener connected with the old credential stays while the old
    // credential is accepted (rotation, rewrites), and is closed once it is
    // retired.
    let id = new_relay_id();
    let (st_tx, st) = tokio::sync::watch::channel(ListenState::Off);
    let (_stop, stop_rx) = tokio::sync::watch::channel(false);
    tokio::spawn(listen(
        cfg(&old),
        id,
        "test".into(),
        Batching::default(),
        |_s: WsStream| {},
        st_tx,
        stop_rx,
    ));
    let mut st2 = st.clone();
    tokio::time::timeout(
        Duration::from_secs(5),
        st2.wait_for(|s| *s == ListenState::Connected),
    )
    .await
    .unwrap()
    .unwrap();
    // Rotation: "new,old", then a file being rewritten (empty, garbage)
    // keeps the set, then "new" alone.
    let wait = |t: String, want: bool| {
        let c = cfg(&t);
        async move {
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                let got = check(&c)
                    .await
                    .map(|r| r.credential_accepted)
                    .unwrap_or(false);
                if got == want {
                    return;
                }
                assert!(Instant::now() < deadline, "credential still {got}");
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }
    };
    std::fs::write(
        &file,
        format!("{},{}\n", token_sha256(&new), token_sha256(&old)),
    )
    .unwrap();
    wait(new.clone(), true).await;
    assert!(accepted(old.clone()).await);
    std::fs::write(&file, "").unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(
        accepted(new.clone()).await && accepted(old.clone()).await,
        "kept"
    );
    std::fs::write(&file, "garbage\n").unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(
        accepted(new.clone()).await && accepted(old.clone()).await,
        "kept"
    );
    std::fs::write(&file, format!("{}\n", token_sha256(&new))).unwrap();
    wait(old.clone(), false).await;
    assert!(accepted(new.clone()).await);
    // The retired credential's listener is closed at once ("credential not
    // accepted") and backs off like a refused credential: no hammering.
    let mut st2 = st.clone();
    tokio::time::timeout(
        Duration::from_secs(5),
        st2.wait_for(|s| *s == ListenState::Failed(RelayError::Unauthorized)),
    )
    .await
    .expect("closed and refused")
    .unwrap();
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(
        *st.borrow(),
        ListenState::Failed(RelayError::Unauthorized),
        "waits (10 s and more) before trying again"
    );
    task.abort();
}

/// Two users on one server (`a`, `b`): every user's ids are its own.
fn two_users(a: &[&str], b: &[&str]) -> String {
    let line = |on: &str, ts: &[&str], label: &str| {
        let hs: Vec<String> = ts.iter().map(|t| token_sha256(t)).collect();
        format!("{on} 2026-12-02  {}  {label}\n", hs.join(","))
    };
    format!(
        "# test\n{}{}",
        line("on", a, "Alice's Mac #1"),
        line("on", b, "Bob")
    )
}

#[test]
fn the_users_file_parses_renders_and_reads_a_plain_list_as_one_user() {
    let (a, a2, b) = (new_token(), new_token(), new_token());
    let f = serve::UsersFile::parse(&two_users(&[&a, &a2], &[&b])).unwrap();
    assert!(!f.legacy);
    assert_eq!(f.users.len(), 2);
    assert_eq!(f.users[0].label, "Alice's Mac #1", "labels may hold #");
    assert_eq!(f.users[0].hashes, vec![hash(&a), hash(&a2)]);
    assert_eq!(f.users[1].added, "2026-12-02");
    // Rendered and read back: the same.
    let text = f.render();
    assert!(text.starts_with(serve::USERS_HEADER), "{text}");
    assert_eq!(serve::UsersFile::parse(&text).unwrap(), f);
    // Nobody left: still the users format (applied: nobody accepted).
    let empty = serve::UsersFile::default().render();
    let e = serve::UsersFile::parse(&empty).unwrap();
    assert!(e.users.is_empty() && !e.legacy && !e.accepts_anyone());
    assert!(
        serve::parse_users(&empty).is_err(),
        "no start without anyone"
    );
    // A plain list of hashes (the earlier file, the Worker's list): one
    // user holding all of them.
    let l =
        serve::UsersFile::parse(&format!("{}\n{}\n", token_sha256(&a), token_sha256(&b))).unwrap();
    assert!(l.legacy);
    assert_eq!(l.users.len(), 1);
    assert_eq!(l.users[0].hashes.len(), 2);
    let c = Credentials::with_users(l.users);
    assert!(c.same_user(&hash(&a), &hash(&b)));
    // Refused: bad state, date, hash, a hash in two users, too many hashes.
    let h = token_sha256(&a);
    for bad in [
        format!("maybe 2026-12-02 {h} x\n"),
        format!("on 2026-1-2 {h} x\n"),
        format!("on 2026-12-02 {} x\n", &h[1..]),
        format!("on 2026-12-02 +{} x\n", &h[1..]),
        format!("on 2026-12-02 {h} x\non 2026-12-02 {h} y\n"),
        format!(
            "on 2026-12-02 {h},{},{},{},{} x\n",
            token_sha256(&b),
            token_sha256(&a2),
            token_sha256(&new_token()),
            token_sha256(&new_token())
        ),
        format!("on 2026-12-02 {h} {}\n", "x".repeat(101)),
        format!("on 2026-12-02 {h} x\n{h}\n"),
    ] {
        assert!(serve::UsersFile::parse(&bad).is_err(), "{bad}");
    }
    // A disabled user's hashes are not accepted.
    let c = Credentials::with_users(
        serve::UsersFile::parse(&format!(
            "off 2026-12-02 {h} a\non 2026-12-02 {} b\n",
            token_sha256(&b)
        ))
        .unwrap()
        .users,
    );
    assert!(!c.accepts(&a) && c.accepts(&b));
    assert!(serve::valid_refusal_message(&"x".repeat(301)).is_err());
    assert!(serve::valid_refusal_message("two\nlines").is_err());
    assert_eq!(
        serve::valid_refusal_message(" Ask ops@example.com ").unwrap(),
        "Ask ops@example.com"
    );
}

async fn server_users(text: &str, refusal: Option<&str>) -> Server {
    Server::start(
        Config {
            listen: "127.0.0.1:0".parse().unwrap(),
            tls: None,
            trust_proxy: false,
            limits: Limits::default(),
            version: "9.9.9".into(),
            observer: None,
            refusal_message: refusal.map(str::to_owned),
        },
        Credentials::with_users(serve::UsersFile::parse(text).unwrap().users),
    )
    .await
    .unwrap()
}

/// Binding: another user's credential neither reaches nor replaces a
/// listener, and is told exactly what an unknown id is told.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn users_do_not_reach_or_take_over_each_others_listeners() {
    let (a, a_next, b) = (new_token(), new_token(), new_token());
    let s = server_users(&two_users(&[&a, &a_next], &[&b]), None).await;
    let up = "Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n";
    let req = |t: &str| format!("Authorization: Bearer {t}\r\n{up}");
    let id = new_relay_id();
    let unknown = new_relay_id();
    let (mut la, mut da, mut ma) = session(&s, &a, &id).await;
    // Bob dials Alice's id: the very answer of an id nobody listens on.
    let theirs = get(&s, &format!("/v1/connect?to={id}"), &req(&b)).await;
    let nobody = get(&s, &format!("/v1/connect?to={unknown}"), &req(&b)).await;
    assert_eq!((theirs.0, body(&theirs.1)), (404, "machine not listening"));
    assert_eq!(
        (theirs.0, body(&theirs.1)),
        (nobody.0, body(&nobody.1)),
        "no oracle"
    );
    // Bob cannot take the id over; Alice's listener is untouched.
    assert_eq!(
        get(&s, &format!("/v1/listen?id={id}"), &req(&b)).await.0,
        404
    );
    assert_eq!(s.counts(), (1, 1));
    // Bob cannot attach to Alice's session either.
    let mut d2 = ws(&s, &format!("/v1/connect?to={id}"), &a_next)
        .await
        .unwrap();
    let open: serde_json::Value = serde_json::from_str(&text(&mut la).await).unwrap();
    let sid = open["s"].as_str().unwrap().to_owned();
    let theirs = get(&s, &format!("/v1/accept?id={id}&s={sid}"), &req(&b)).await;
    assert_eq!((theirs.0, body(&theirs.1)), (404, "no such session"));
    // Alice's rotating credential is Alice's: accepted on her listener.
    let mut m2 = ws(&s, &format!("/v1/accept?id={id}&s={sid}"), &a)
        .await
        .unwrap();
    assert_eq!(text(&mut m2).await, r#"{"t":"ready"}"#);
    assert_eq!(text(&mut d2).await, r#"{"t":"ready"}"#);
    // Still spliced.
    da.send(Message::binary(vec![7])).await.unwrap();
    assert_eq!(bin(&mut ma).await, vec![7]);
    // Bob's own id works for Bob, and Alice cannot reach it.
    let bid = new_relay_id();
    let (_lb, _db, _mb) = session(&s, &b, &bid).await;
    assert_eq!(
        get(&s, &format!("/v1/connect?to={bid}"), &req(&a)).await.0,
        404
    );
    // Live counts per hash (the operator's list).
    let u = s.usage();
    assert_eq!(u[&hash(&a)], (1, 1));
    assert_eq!(u[&hash(&a_next)], (0, 1));
    assert_eq!(u[&hash(&b)], (1, 1));
    // Alice reconnects (same user, the next credential): replaces hers.
    let _la2 = ws(&s, &format!("/v1/listen?id={id}"), &a_next)
        .await
        .unwrap();
    assert_eq!(closed(&mut la, Duration::from_secs(5)).await, Some(4000));
}

/// Revocation: disabling or removing a user closes its listeners and
/// sessions at once with 4001 "credential not accepted"; others stay.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_revoked_user_is_disconnected_at_once_and_others_stay() {
    let (a, b) = (new_token(), new_token());
    let text_ab = two_users(&[&a], &[&b]);
    // The server's credentials, to change as a reload does.
    let creds = Credentials::with_users(serve::UsersFile::parse(&text_ab).unwrap().users);
    let s2 = Server::start(
        Config {
            listen: "127.0.0.1:0".parse().unwrap(),
            tls: None,
            trust_proxy: false,
            limits: Limits::default(),
            version: "9.9.9".into(),
            observer: None,
            refusal_message: None,
        },
        creds.clone(),
    )
    .await
    .unwrap();
    let (ida, idb) = (new_relay_id(), new_relay_id());
    let (mut la, mut da, mut ma) = session(&s2, &a, &ida).await;
    let (mut lb, mut db, mut mb) = session(&s2, &b, &idb).await;
    // Bob is disabled (the operator's `relay users disable`).
    let mut f = serve::UsersFile::parse(&text_ab).unwrap();
    f.users[1].enabled = false;
    creds.set_users(f.users.clone());
    for w in [&mut lb, &mut db, &mut mb] {
        assert_eq!(closed(w, Duration::from_secs(5)).await, Some(4001));
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(s2.counts(), (1, 1), "Alice stays");
    da.send(Message::binary(vec![1])).await.unwrap();
    assert_eq!(bin(&mut ma).await, vec![1]);
    assert_eq!(
        ws(&s2, &format!("/v1/listen?id={idb}"), &b).await.err(),
        Some(401)
    );
    // Re-enabled: Bob comes back on his id.
    f.users[1].enabled = true;
    creds.set_users(f.users.clone());
    let _lb = ws(&s2, &format!("/v1/listen?id={idb}"), &b).await.unwrap();
    // Alice removed: hers closed too.
    f.users.remove(0);
    creds.set_users(f.users.clone());
    assert_eq!(closed(&mut la, Duration::from_secs(5)).await, Some(4001));
    assert_eq!(closed(&mut da, Duration::from_secs(5)).await, Some(4001));
}

/// The operator's refusal message reaches a refused client (`relay
/// check`), only then; `/healthz/users` gives live counts on this host only.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_refusal_message_and_live_counts() {
    let (a, b) = (new_token(), new_token());
    let s = server_users(
        &two_users(&[&a], &[&b]),
        Some("Not yet? Ask ops@example.com."),
    )
    .await;
    let cfg = |t: &str| RelayConfig {
        url: format!("http://{}", s.addr),
        token: t.to_owned(),
    };
    let r = check(&cfg(&new_token())).await.unwrap();
    assert!(!r.credential_accepted);
    assert_eq!(
        r.refusal_message.as_deref(),
        Some("Not yet? Ask ops@example.com.")
    );
    let r = check(&cfg(&a)).await.unwrap();
    assert!(r.credential_accepted && r.refusal_message.is_none());
    let (c, t) = get(&s, "/v1/check", "").await;
    assert_eq!(
        (c, body(&t)),
        (401, "unauthorized\nNot yet? Ask ops@example.com.")
    );
    // Without a message: the Worker's body.
    let plain = server_users(&two_users(&[&a], &[&b]), None).await;
    assert_eq!(body(&get(&plain, "/v1/check", "").await.1), "unauthorized");
    // Live counts: from this host (no proxy) only.
    let id = new_relay_id();
    let _l = ws(&s, &format!("/v1/listen?id={id}"), &b).await.unwrap();
    let u = serve::live_usage(&s.addr.to_string()).await.unwrap();
    assert_eq!(u[&token_sha256(&b)], (1, 0));
    assert!(!u.contains_key(&token_sha256(&a)));
    let (c, t) = get(&s, "/healthz/users", "X-Forwarded-For: 203.0.113.9\r\n").await;
    assert_eq!((c, body(&t)), (404, ""));
}

fn tempdir() -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("yahui-serve-test-{}", new_relay_id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}
