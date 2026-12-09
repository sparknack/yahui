//! `relay serve --tls-cert/--tls-key`: HTTPS by the relay itself, the
//! certificate reloaded when its files change. The test certificate comes
//! from a private test CA that only debug builds can be told to trust
//! (`YAHUI_RELAY_TEST_CA`); without it the certificate is refused, as a
//! private CA is for every release build. (Own test binary: the client's
//! TLS configuration is made once per process.)

use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use yahui_relay::serve::{self, Limits};
use yahui_relay::*;

struct Ca {
    cert: rcgen::Certificate,
    key: rcgen::KeyPair,
}

fn ca() -> Ca {
    let key = rcgen::KeyPair::generate().unwrap();
    let mut p = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap();
    p.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
    p.distinguished_name
        .push(rcgen::DnType::CommonName, "Yahui relay test CA");
    let cert = p.self_signed(&key).unwrap();
    Ca { cert, key }
}

/// A leaf for 127.0.0.1 and localhost: (cert PEM, key PEM, cert DER).
fn leaf(ca: &Ca) -> (String, String, Vec<u8>) {
    let key = rcgen::KeyPair::generate().unwrap();
    let mut p = rcgen::CertificateParams::new(vec!["localhost".to_owned()]).unwrap();
    p.subject_alt_names
        .push(rcgen::SanType::IpAddress("127.0.0.1".parse().unwrap()));
    let c = p.signed_by(&key, &ca.cert, &ca.key).unwrap();
    (c.pem(), key.serialize_pem(), c.der().to_vec())
}

/// The certificate the server presents, with a client that trusts `roots`.
async fn presented(
    addr: std::net::SocketAddr,
    roots: rustls::RootCertStore,
) -> Result<Vec<u8>, String> {
    let cfg = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_root_certificates(roots)
    .with_no_client_auth();
    let tcp = tokio::net::TcpStream::connect(addr)
        .await
        .map_err(|e| e.to_string())?;
    let s = tokio_rustls::TlsConnector::from(Arc::new(cfg))
        .connect(
            rustls::pki_types::ServerName::try_from("127.0.0.1").unwrap(),
            tcp,
        )
        .await
        .map_err(|e| e.to_string())?;
    Ok(s.get_ref().1.peer_certificates().unwrap()[0].to_vec())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn https_by_the_relay_itself_with_a_reloaded_certificate() {
    let dir = std::env::temp_dir().join(format!("yahui-serve-tls-{}", new_relay_id()));
    std::fs::create_dir_all(&dir).unwrap();
    let ca = ca();
    std::fs::write(dir.join("ca.pem"), ca.cert.pem()).unwrap();
    // Test-only trust root (debug builds; never in a release build).
    std::env::set_var("YAHUI_RELAY_TEST_CA", dir.join("ca.pem"));
    let (cert, key, der1) = leaf(&ca);
    std::fs::write(dir.join("cert.pem"), &cert).unwrap();
    std::fs::write(dir.join("key.pem"), &key).unwrap();
    let token = new_token();
    std::fs::write(dir.join("credentials"), token_sha256(&token)).unwrap();
    let addr = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    // The key without the certificate (and the reverse) is refused.
    let mut opts = serve::RunOptions {
        listen: addr,
        credentials_file: dir.join("credentials"),
        tls_cert: None,
        tls_key: Some(dir.join("key.pem")),
        trust_proxy: false,
        limits: Limits::default(),
        version: "t".into(),
        reload_interval: Duration::from_millis(50),
        observer: None,
        refusal_message: None,
    };
    assert!(serve::run(opts).await.is_err());
    opts = serve::RunOptions {
        listen: addr,
        credentials_file: dir.join("credentials"),
        tls_cert: Some(dir.join("cert.pem")),
        tls_key: Some(dir.join("key.pem")),
        trust_proxy: false,
        limits: Limits::default(),
        version: "t".into(),
        reload_interval: Duration::from_millis(50),
        observer: None,
        refusal_message: None,
    };
    let task = tokio::spawn(serve::run(opts));
    let cfg = RelayConfig {
        url: format!("https://{addr}"),
        token: token.clone(),
    };
    let deadline = Instant::now() + Duration::from_secs(5);
    let r = loop {
        match check(&cfg).await {
            Ok(r) => break r,
            Err(e) => {
                assert!(Instant::now() < deadline, "{e}");
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }
    };
    assert!(r.credential_accepted && r.protocol == 1, "{r:?}");

    // Hub and device through it (wss://).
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
    let mut s = dial(&cfg, &id, Batching::default()).await.unwrap();
    s.write_all(b"over tls").await.unwrap();
    let mut b = [0u8; 8];
    tokio::time::timeout(Duration::from_secs(5), s.read_exact(&mut b))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&b, b"over tls");

    // Only the web PKI: the private test CA is refused.
    let mut public = rustls::RootCertStore::empty();
    public.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    assert!(presented(addr, public).await.is_err());
    let mut test_roots = rustls::RootCertStore::empty();
    test_roots
        .add(rustls::pki_types::CertificateDer::from(
            ca.cert.der().to_vec(),
        ))
        .unwrap();
    assert_eq!(presented(addr, test_roots.clone()).await.unwrap(), der1);

    // A renewed certificate is served without a restart; the open
    // session keeps going.
    let (cert2, key2, der2) = leaf(&ca);
    std::fs::write(dir.join("key.pem"), &key2).unwrap();
    std::fs::write(dir.join("cert.pem"), &cert2).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while presented(addr, test_roots.clone()).await.ok().as_deref() != Some(der2.as_slice()) {
        assert!(
            Instant::now() < deadline,
            "the new certificate is not served"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    s.write_all(b"still on").await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), s.read_exact(&mut b))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&b, b"still on");
    // A broken file keeps the previous certificate.
    std::fs::write(dir.join("cert.pem"), "not a certificate").unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(presented(addr, test_roots).await.unwrap(), der2);
    task.abort();
    let _ = std::fs::remove_dir_all(&dir);
}
