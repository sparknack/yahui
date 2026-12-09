//! Pairing and device management through a real hub over TCP
//! (docs/02-gateway/02.07): the owner opens a pairing window on the local
//! socket, a device pairs with the payload text over mutual TLS and then
//! connects with its key. Covers one-time, expired, withdrawn and unknown
//! codes; a wrong fingerprint; revocation that drops live connections;
//! read-only devices; the owner-only methods; the listener switch; and the
//! address list pushed to connected devices.

use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;
use yahui_client::conn::{ConnectError, Connection};
use yahui_client::{pair, Client, ClientOptions, Event, Invite, PairError};
use yahui_protocol::pairing::PairingPayload;

#[path = "support/testhub.rs"]
mod testhub;
use testhub::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_device_pairs_with_the_code_and_connects_with_its_key() {
    let h = TestHub::start().await;
    // Listening is off until the owner turns it on; no window without it.
    let st = h.call("hub.status", json!({})).await.unwrap();
    assert_eq!(st["listening"]["enabled"], false);
    assert_eq!(st["version"], "9.9.9 (test)");
    let e = h
        .call("pairing.start", json!({"permission": "control"}))
        .await
        .unwrap_err();
    assert_eq!(e.code().as_deref(), Some("capability_unavailable"));
    let st = h.listen(true).await;
    assert!(!st["addresses"].as_array().unwrap().is_empty(), "{st}");

    let (pid, text) = h.start_pairing("control", None).await;
    let payload = PairingPayload::decode(&text).unwrap();
    assert_eq!(payload.cert_sha256, h.hub.store().cert_sha256());
    assert_eq!(payload.hub_name, "Desk Mac");
    let st = h
        .call("pairing.status", json!({"pairing_id": pid}))
        .await
        .unwrap();
    assert_eq!(st["state"], "pending");

    let invite = pair(&text, "Test Phone", "iPhone", &opts()).await.unwrap();
    assert_eq!(invite.gateway_id, h.hub.store().gateway_id());
    assert_eq!(invite.permission.as_str(), "control");
    assert_eq!(invite.hub_name, "Desk Mac");
    // The registry holds the public key only.
    let raw = std::fs::read_to_string(h.hub.store().devices_path()).unwrap();
    assert!(!raw.contains(&invite.device_key));
    let st = h
        .call("pairing.status", json!({"pairing_id": pid}))
        .await
        .unwrap();
    assert_eq!(st["state"], "paired");
    assert_eq!(st["device"]["name"], "Test Phone");

    // The code works once. With no code open at all, an unknown key does
    // not even finish the TLS handshake (it learns nothing but "no").
    let again = pair(&text, "Another", "iPhone", &opts()).await.unwrap_err();
    assert_eq!(again, PairError::Invalid("cancelled".into()));
    // While another code is open, the reason comes through.
    let (other, _) = h.start_pairing("read", None).await;
    let again = pair(&text, "Another", "iPhone", &opts()).await.unwrap_err();
    assert_eq!(again, PairError::Invalid("used".into()));
    h.call("pairing.cancel", json!({"pairing_id": other}))
        .await
        .unwrap();

    // The device connects with its key; the owner sees it connected.
    let (c, _n) = Connection::connect(&invite, &opts()).await.unwrap();
    assert_eq!(c.hello["device_id"], json!(invite.device_id));
    assert_eq!(c.hello["permission"], "control");
    assert_eq!(c.hello["connection"]["route"], "loopback");
    assert!(!c.hello_addresses().is_empty());
    let devices = h.devices().await;
    assert_eq!(devices.len(), 1);
    assert_eq!(devices[0]["name"], "Test Phone");
    assert_eq!(devices[0]["kind"], "iPhone");
    assert_eq!(devices[0]["connections"].as_array().unwrap().len(), 1);
    assert_eq!(
        devices[0]["connections"][0]["via"],
        json!(c.address()),
        "the route the device took"
    );
    let st = h.call("hub.status", json!({})).await.unwrap();
    assert_eq!(st["connected_devices"], 1);
    assert_eq!(st["paired_devices"], 1);
    // A device is not the owner.
    for m in ["devices.list", "pairing.start", "hub.status", "hub.stop"] {
        let e = c
            .request(m, json!({"permission": "read"}))
            .await
            .unwrap_err();
        assert_eq!(e.code().as_deref(), Some("forbidden"), "{m}");
    }
    assert!(c.request("hub.ping", json!({})).await.is_ok());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn expired_withdrawn_and_unknown_codes_are_refused() {
    let h = TestHub::start().await;
    h.listen(true).await;
    // An open code lets unknown keys finish the handshake (to claim).
    let (_open, _) = h.start_pairing("read", None).await;
    // Expired.
    let (_, text) = h.start_pairing("read", Some(1)).await;
    tokio::time::sleep(Duration::from_millis(1300)).await;
    assert_eq!(
        pair(&text, "p", "iPhone", &opts()).await.unwrap_err(),
        PairError::Expired
    );
    // Withdrawn by the owner (the sheet closed).
    let (pid, text) = h.start_pairing("read", None).await;
    let r = h
        .call("pairing.cancel", json!({"pairing_id": pid}))
        .await
        .unwrap();
    assert_eq!(r["cancelled"], true);
    assert_eq!(
        pair(&text, "p", "iPhone", &opts()).await.unwrap_err(),
        PairError::Invalid("cancelled".into())
    );
    // A code the hub never made.
    let mut p = PairingPayload::decode(&text).unwrap();
    p.code = "0000000000000000000000000".into();
    assert_eq!(
        pair(&p.encode(), "p", "iPhone", &opts()).await.unwrap_err(),
        PairError::Invalid("unknown".into())
    );
    // Not a pairing text at all.
    assert!(matches!(
        pair("hello", "p", "iPhone", &opts()).await.unwrap_err(),
        PairError::NotPairing(_)
    ));
    assert!(h.devices().await.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_owner_leaving_withdraws_its_codes() {
    let h = TestHub::start().await;
    h.listen(true).await;
    // A second owner connection opens a window, then goes away.
    let sock = h._dir.path().join("run/hub.sock");
    let inv = Invite::local(h.hub.store().gateway_id(), &sock);
    let (o2, _n) = Connection::connect(&inv, &opts()).await.unwrap();
    let r = o2
        .request("pairing.start", json!({"permission": "control"}))
        .await
        .unwrap();
    let text = r["payload"].as_str().unwrap().to_owned();
    let pid = r["pairing_id"].as_str().unwrap().to_owned();
    o2.close();
    drop(o2);
    let mut state = Value::Null;
    for _ in 0..100 {
        state = h
            .call("pairing.status", json!({"pairing_id": pid}))
            .await
            .unwrap();
        if state["state"] == "cancelled" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(state["state"], "cancelled");
    assert_eq!(
        pair(&text, "p", "iPhone", &opts()).await.unwrap_err(),
        PairError::Invalid("cancelled".into())
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_wrong_fingerprint_is_refused_before_the_code_is_sent() {
    let h = TestHub::start().await;
    h.listen(true).await;
    let (pid, text) = h.start_pairing("control", None).await;
    let mut p = PairingPayload::decode(&text).unwrap();
    p.cert_sha256 = "ab".repeat(32);
    assert_eq!(
        pair(&p.encode(), "p", "iPhone", &opts()).await.unwrap_err(),
        PairError::WrongHub
    );
    // The code never reached the hub: it still works with the right fingerprint.
    let st = h
        .call("pairing.status", json!({"pairing_id": pid}))
        .await
        .unwrap();
    assert_eq!(st["state"], "pending");
    pair(&text, "p", "iPhone", &opts()).await.unwrap();
    // And a connection with a wrong pin never reaches hello.
    let invite = {
        let (_, t) = h.start_pairing("read", None).await;
        pair(&t, "q", "iPad", &opts()).await.unwrap()
    };
    let mut bad = invite.clone();
    bad.cert_sha256 = "cd".repeat(32);
    let e = Connection::connect(&bad, &opts()).await.err().unwrap();
    assert!(e.is_identity_mismatch(), "{e}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn revoking_drops_live_connections_and_refuses_the_key() {
    let h = TestHub::start().await;
    h.listen(true).await;
    let (_, t1) = h.start_pairing("control", None).await;
    let one = pair(&t1, "one", "iPhone", &opts()).await.unwrap();
    let (_, t2) = h.start_pairing("read", None).await;
    let two = pair(&t2, "two", "iPad", &opts()).await.unwrap();
    let (c1, _n1) = Connection::connect(&one, &opts()).await.unwrap();
    let (c2, _n2) = Connection::connect(&two, &opts()).await.unwrap();

    let r = h
        .call("devices.revoke", json!({"device_id": one.device_id}))
        .await
        .unwrap();
    assert_eq!(r["revoked"], true);
    tokio::time::timeout(Duration::from_secs(2), c1.closed())
        .await
        .expect("dropped at once");
    match Connection::connect(&one, &opts()).await {
        Err(e @ ConnectError::Refused(_)) => {
            assert_eq!(e.api().unwrap().code.as_str(), "device_revoked")
        }
        other => panic!("revoked key must be refused: {:?}", other.err()),
    }
    assert!(!c2.is_closed(), "the other device stays");
    assert!(c2.request("hub.ping", json!({})).await.is_ok());
    let devices = h.devices().await;
    let one_rec = devices
        .iter()
        .find(|d| d["id"] == json!(one.device_id))
        .unwrap();
    assert_eq!(one_rec["revoked"], true);
    assert!(one_rec["last_seen_unix"].as_u64().unwrap() > 0);

    // The multi-hub client reports the refusal (the phone shows "removed").
    let cl = Client::start(vec![one.clone()], ClientOptions::default());
    let deadline = tokio::time::Instant::now() + T;
    while cl.hub_refusal(0).is_none() {
        assert!(tokio::time::Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(cl.hub_refusal(0).as_deref(), Some("device_revoked"));
    cl.shutdown();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_read_only_device_cannot_control() {
    let h = TestHub::start().await;
    h.listen(true).await;
    let (_, t) = h.start_pairing("read", None).await;
    let ro = pair(&t, "ro", "iPhone", &opts()).await.unwrap();
    assert_eq!(ro.permission.as_str(), "read");
    let (c, _n) = Connection::connect(&ro, &opts()).await.unwrap();
    assert_eq!(c.hello["permission"], "read");
    let caps: Vec<String> = serde_json::from_value(c.hello["capabilities"].clone()).unwrap();
    assert!(!caps
        .iter()
        .any(|x| x == "command.submit" || x == "terminal.view"));
    for m in ["command.submit", "terminal.view.open", "command.resolve"] {
        let e = c
            .request(m, json!({"machine_id": "m_any", "command_id": "c1"}))
            .await
            .unwrap_err();
        assert_eq!(e.code().as_deref(), Some("forbidden"), "{m}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn turning_listening_off_drops_devices_and_closes_the_port() {
    let h = TestHub::start().await;
    h.listen(true).await;
    let (_, t) = h.start_pairing("control", None).await;
    let inv = pair(&t, "p", "iPhone", &opts()).await.unwrap();
    let (c, _n) = Connection::connect(&inv, &opts()).await.unwrap();
    let st = h.listen(false).await;
    assert_eq!(st["listening"]["enabled"], false);
    assert!(st["addresses"].as_array().unwrap().is_empty());
    tokio::time::timeout(Duration::from_secs(2), c.closed())
        .await
        .expect("devices are dropped");
    let e = Connection::connect(&inv, &opts()).await.err().unwrap();
    assert!(matches!(e, ConnectError::Io(_)), "{e}");
    // The owner is unaffected.
    assert!(h.call("hub.ping", json!({})).await.is_ok());
    // The setting persists.
    assert!(!h.hub.store().load_listen().enabled);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_tls_client_without_a_device_certificate_is_refused() {
    let h = TestHub::start().await;
    h.listen(true).await;
    let addr = h.hub.addresses()[0].clone();
    // A plain TLS client that pins the hub but has no key: the handshake fails.
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    #[derive(Debug)]
    struct Any(Arc<rustls::crypto::CryptoProvider>);
    impl rustls::client::danger::ServerCertVerifier for Any {
        fn verify_server_cert(
            &self,
            _: &rustls::pki_types::CertificateDer<'_>,
            _: &[rustls::pki_types::CertificateDer<'_>],
            _: &rustls::pki_types::ServerName<'_>,
            _: &[u8],
            _: rustls::pki_types::UnixTime,
        ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
            Ok(rustls::client::danger::ServerCertVerified::assertion())
        }
        fn verify_tls12_signature(
            &self,
            _: &[u8],
            _: &rustls::pki_types::CertificateDer<'_>,
            _: &rustls::DigitallySignedStruct,
        ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
            Err(rustls::Error::General("no".into()))
        }
        fn verify_tls13_signature(
            &self,
            m: &[u8],
            c: &rustls::pki_types::CertificateDer<'_>,
            d: &rustls::DigitallySignedStruct,
        ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
            rustls::crypto::verify_tls13_signature(
                m,
                c,
                d,
                &self.0.signature_verification_algorithms,
            )
        }
        fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
            self.0.signature_verification_algorithms.supported_schemes()
        }
    }
    let cfg = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(Any(provider)))
        .with_no_client_auth();
    let tcp = tokio::net::TcpStream::connect(&addr).await.unwrap();
    let name = rustls::pki_types::ServerName::try_from("yahui-hub").unwrap();
    let r = tokio_rustls::TlsConnector::from(Arc::new(cfg))
        .connect(name, tcp)
        .await;
    // TLS 1.3: the client may finish before the server's alert arrives;
    // then the first read fails.
    if let Ok(mut s) = r {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let _ = s.write_all(&[0, 0, 0, 2, b'{', b'}']).await;
        let mut b = [0u8; 16];
        let n = tokio::time::timeout(T, s.read(&mut b)).await.unwrap();
        assert!(
            !matches!(n, Ok(k) if k > 0),
            "the hub answered a client without a key"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn connected_devices_learn_new_addresses() {
    // 127.0.0.2 stands in for a new address below: bindable on Linux, not on
    // macOS without a loopback alias (then this test cannot run there).
    if std::net::TcpListener::bind("127.0.0.2:0").is_err() {
        eprintln!("skipped: 127.0.0.2 is not bindable on this host");
        return;
    }
    let h = TestHub::start().await;
    h.listen(true).await;
    let (_, t) = h.start_pairing("control", None).await;
    let inv = pair(&t, "p", "iPhone", &opts()).await.unwrap();
    let cl = Client::start(
        vec![inv.clone()],
        ClientOptions {
            connect: opts(),
            ..ClientOptions::default()
        },
    );
    let mut ev = cl.subscribe();
    let deadline = tokio::time::Instant::now() + T;
    while cl.hub_address(0).is_none() {
        assert!(tokio::time::Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    // DHCP hands the Mac a new (private) address: the hub listens on it
    // too and tells the device. (127.0.0.2 stands in: bindable here.)
    h.ips.lock().unwrap().push("127.0.0.2".parse().unwrap());
    let got = tokio::time::timeout(T, async {
        loop {
            if let Ok(Event::HubAddresses { addresses, .. }) = ev.recv().await {
                if addresses.iter().any(|a| a.starts_with("127.0.0.2:")) {
                    return addresses;
                }
            }
        }
    })
    .await
    .expect("the new address is pushed");
    // The working address stays first; the stored credential follows.
    assert_eq!(got[0], cl.hub_address(0).unwrap());
    assert_eq!(cl.hub_invite(0).unwrap().addresses, got);
    // After a network change the connection is probed and kept (it answers).
    cl.network_changed(Duration::from_secs(2));
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(cl.hub_address(0).is_some());
    cl.shutdown();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_unreachable_hub_is_reported_as_such() {
    let h = TestHub::start().await;
    h.listen(true).await;
    let (_, t) = h.start_pairing("control", None).await;
    let mut p = PairingPayload::decode(&t).unwrap();
    // A port nobody listens on (bound, then closed).
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = free.local_addr().unwrap().port();
    drop(free);
    p.addresses = vec![format!("127.0.0.1:{port}")];
    assert!(matches!(
        pair(&p.encode(), "p", "iPhone", &opts()).await.unwrap_err(),
        PairError::Unreachable(_)
    ));
    // One dead address among good ones does not matter.
    let mut p2 = PairingPayload::decode(&t).unwrap();
    p2.addresses.insert(0, format!("127.0.0.1:{port}"));
    pair(&p2.encode(), "p", "iPhone", &opts()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hub_stop_ends_the_hub() {
    let h = TestHub::start().await;
    let r = h.call("hub.stop", json!({})).await.unwrap();
    assert_eq!(r["stopping"], true);
    tokio::time::timeout(Duration::from_secs(5), h.owner.closed())
        .await
        .expect("the hub stops and drops its owner");
    wait_for("socket removed", || {
        !h._dir.path().join("run/hub.sock").exists()
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_device_is_renamed_by_itself_or_by_the_owner() {
    let h = TestHub::start().await;
    h.listen(true).await;
    let (_, t) = h.start_pairing("control", None).await;
    let inv = pair(&t, "iPhone", "iPhone", &opts()).await.unwrap();
    let (c, _n) = Connection::connect(&inv, &opts()).await.unwrap();
    let rev = |h: &TestHub| h.hub.store().load_devices().unwrap().revision;
    let before = rev(&h);
    c.request("device.rename", json!({"name": " Anna's iPhone "}))
        .await
        .unwrap();
    assert_eq!(h.devices().await[0]["name"], "Anna's iPhone");
    assert!(
        rev(&h) > before,
        "a new revision: the machines get the name"
    );
    h.call(
        "devices.rename",
        json!({"device_id": inv.device_id, "name": "Work phone"}),
    )
    .await
    .unwrap();
    assert_eq!(h.devices().await[0]["name"], "Work phone");
    assert!(c
        .request("device.rename", json!({"name": "  "}))
        .await
        .is_err());
    // The owner's method is the owner's.
    let e = c
        .request(
            "devices.rename",
            json!({"device_id": inv.device_id, "name": "x"}),
        )
        .await
        .unwrap_err();
    assert_eq!(e.code().as_deref(), Some("forbidden"));
}
