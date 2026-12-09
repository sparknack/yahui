//! A request the hub never answers (a request lost between a hub and a
//! machine while its link was replaced): the caller gets a
//! retryable error within the request's limit, never a pending forever.
//! The hub here answers `session.hello` on a local socket, then reads and
//! answers nothing.

use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use yahui_client::conn::{CallError, ConnectOptions, Connection};
use yahui_client::Invite;

async fn read_frame(s: &mut tokio::net::UnixStream) -> Option<Vec<u8>> {
    let mut h = [0u8; 4];
    s.read_exact(&mut h).await.ok()?;
    let mut b = vec![0u8; u32::from_be_bytes(h) as usize];
    s.read_exact(&mut b).await.ok()?;
    Some(b)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unanswered_request_fails_within_its_limit() {
    let path = std::env::temp_dir().join(format!("yahui-unanswered-{}.sock", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let l = tokio::net::UnixListener::bind(&path).unwrap();
    tokio::spawn(async move {
        let (mut s, _) = l.accept().await.unwrap();
        let _hello = read_frame(&mut s).await.unwrap();
        let r = serde_json::to_vec(&serde_json::json!({"jsonrpc": "2.0", "id": "hello", "result": {"gateway_id": "gw"}})).unwrap();
        s.write_all(&(r.len() as u32).to_be_bytes()).await.unwrap();
        s.write_all(&r).await.unwrap();
        // Everything after: read, never answered.
        while read_frame(&mut s).await.is_some() {}
    });
    let (conn, _notes) = Connection::connect(&Invite::local("gw", &path), &ConnectOptions::default())
        .await
        .unwrap();
    let t0 = Instant::now();
    let e = conn
        .request_within("attachment.begin", serde_json::json!({}), Duration::from_millis(300))
        .await
        .unwrap_err();
    assert!(matches!(e, CallError::Timeout(_)), "{e:?}");
    assert!(t0.elapsed() < Duration::from_secs(2), "within the limit");
    // Retryable, in the protocol's words.
    let api = e.api().expect("an API error");
    assert_eq!(api.code.as_str(), "runtime_offline");
    // The default limit applies to every request.
    assert_eq!(yahui_client::conn::REQUEST_TIMEOUT, Duration::from_secs(120));
}
