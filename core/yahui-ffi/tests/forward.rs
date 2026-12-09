//! Port forwarding as Swift drives it: a click on a `localhost` link of a
//! machine behind the hub's bridge (`open_link`), the forwards list and
//! its events, a refused port, a read device, stop.

#[path = "../../yahui-hub/tests/common/mod.rs"]
mod common;

use common::{wait_hub_online, World, TIMEOUT};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use yahui_ffi::*;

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

/// A one-answer HTTP server on the machine's loopback.
async fn http() -> u16 {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let Ok((mut s, _)) = l.accept().await else {
                return;
            };
            tokio::spawn(async move {
                let mut b = [0u8; 4096];
                let n = s.read(&mut b).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&b[..n]).into_owned();
                let path = req.split(' ').nth(1).unwrap_or("/").to_owned();
                let body = format!("remote {path}");
                let _ = s
                    .write_all(
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        )
                        .as_bytes(),
                    )
                    .await;
            });
        }
    });
    port
}

async fn get(port: u16, path: &str) -> String {
    let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .unwrap();
    s.write_all(format!("GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").as_bytes())
        .await
        .unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).await.unwrap();
    out.split("\r\n\r\n").nth(1).unwrap_or_default().to_owned()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn open_a_localhost_link_list_and_stop() {
    let w = World::new();
    let a = w.source("A").start();
    let b = w.source("B").start();
    let ha = w.hub("HA", &a, &[&b]).start();
    let bm = b.machine_id();
    wait_hub_online(&ha, &[a.machine_id(), bm.clone()]).await;
    let config = || ClientConfig {
        connect_timeout_ms: 3000,
        ..ClientConfig::default()
    };
    let c = YahuiClient::new(
        serde_json::to_string(&ha.device("mac", "control")).unwrap(),
        config(),
    )
    .unwrap();
    c.wait_discovery().await.unwrap();
    let port = http().await;
    let feed = c.forward_events();

    // The pure helpers.
    let url = format!("http://localhost:{port}/app?x=1#top");
    let plan = link_plan(url.clone(), false);
    assert!(plan.forward && plan.remote_port == Some(port));
    assert!(!link_plan(url.clone(), true).forward);
    assert!(!link_plan("https://example.com/".into(), false).forward);
    assert_eq!(
        link_rewrite(url.clone(), 4000).as_deref(),
        Some("http://localhost:4000/app?x=1#top")
    );

    // A click.
    let LinkOpenRecord::Forwarded {
        url: local,
        forward,
    } = c
        .clone()
        .open_link(bm.clone(), url.clone(), false)
        .await
        .unwrap()
    else {
        panic!("not forwarded")
    };
    assert_eq!(forward.state, ForwardStateRecord::Active);
    assert_eq!(forward.machine_id, bm);
    assert_eq!(
        local,
        format!("http://localhost:{}/app?x=1#top", forward.local_port)
    );
    assert_eq!(get(forward.local_port, "/app?x=1").await, "remote /app?x=1");
    // The link on the machine itself opens as is.
    assert_eq!(
        c.clone()
            .open_link(bm.clone(), url.clone(), true)
            .await
            .unwrap(),
        LinkOpenRecord::AsIs { url: url.clone() }
    );
    // Events: starting, active, then counts.
    let mut states = Vec::new();
    while states.len() < 2 {
        match tokio::time::timeout(TIMEOUT, feed.clone().next())
            .await
            .unwrap()
        {
            Some(ForwardEventRecord::Changed { forward }) => states.push(forward.state),
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(
        states,
        [ForwardStateRecord::Starting, ForwardStateRecord::Active]
    );
    let counted = until("the counts", || {
        c.forward_list()
            .into_iter()
            .find(|f| f.total_connections >= 1 && f.open_connections == 0 && f.bytes_in > 0)
    })
    .await;
    assert_eq!(counted.id, forward.id);

    // Nothing listens: refused, listed as failed; nothing local opened.
    let closed = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let free = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    match c.clone().forward_open(bm.clone(), closed, Some(free)).await {
        Err(FfiError::Refused { code, .. }) => assert_eq!(code, "connection_refused"),
        other => panic!("{other:?}"),
    }
    assert!(c.forward_list().iter().any(|f| f.remote_port == closed
        && f.state
            == ForwardStateRecord::Failed {
                reason: "connection_refused".into()
            }));

    // A read device may not forward.
    let ro = YahuiClient::new(
        serde_json::to_string(&ha.device("phone", "read")).unwrap(),
        config(),
    )
    .unwrap();
    ro.wait_discovery().await.unwrap();
    match ro.clone().open_link(bm.clone(), url.clone(), false).await {
        Err(FfiError::Refused { code, .. }) => assert_eq!(code, "forbidden"),
        other => panic!("{other:?}"),
    }

    // Stop: gone from the list, the port closes, the feed says so.
    assert!(c.forward_stop(forward.id.clone()));
    assert!(!c.forward_list().iter().any(|f| f.id == forward.id));
    until("the listener closes", || {
        std::net::TcpStream::connect(("127.0.0.1", forward.local_port))
            .is_err()
            .then_some(())
    })
    .await;
    let deadline = Instant::now() + TIMEOUT;
    loop {
        assert!(Instant::now() < deadline, "no stop event");
        let e = tokio::time::timeout(TIMEOUT, feed.clone().next())
            .await
            .unwrap();
        if matches!(&e, Some(ForwardEventRecord::Changed { forward: fw })
            if fw.id == forward.id && fw.state == ForwardStateRecord::Stopped)
        {
            break;
        }
    }
    // Shutting the client down ends the feed.
    c.shutdown();
    assert_eq!(feed.clone().next().await, None);
}
