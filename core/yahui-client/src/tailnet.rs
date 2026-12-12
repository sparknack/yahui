//! The device's own tailnet node as a transport (docs/02-gateway/02.09):
//! while the node runs, a hub address that is in a tailnet gets a second
//! candidate, `tailnet:<address>`, dialled through the node
//! ([`TailnetDialer`]) instead of the system. The same TLS and hello run
//! on top. The form exists only inside a race: a link records the plain
//! address (route word `tailnet`), and an invite never holds the form.

use crate::conn::Duplex;
use std::future::Future;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

/// The prefix of a candidate dialled through the node.
pub const PREFIX: &str = "tailnet:";

/// A dial through the node.
pub type DialFuture = Pin<Box<dyn Future<Output = io::Result<Box<dyn Duplex>>> + Send>>;

/// The node as the client library uses it: the app's process-wide node,
/// or a fake in tests.
pub trait TailnetDialer: Send + Sync + std::fmt::Debug {
    /// The node is in the tailnet now: `tailnet:` candidates are raced only then.
    fn running(&self) -> bool;
    /// A byte stream to `addr` (`host:port`) within `timeout`. Dropping
    /// the future abandons the dial.
    fn dial(&self, addr: &str, timeout: Duration) -> DialFuture;
}

/// Whether `addr` is `host:port` with a tailnet host: an IPv4 address in
/// 100.64.0.0/10, an IPv6 address in fd7a:115c:a1e0::/48, or a name
/// ending in `.ts.net` (any case, an optional final dot).
pub fn is_tailnet_address(addr: &str) -> bool {
    if let Ok(sa) = addr.parse::<SocketAddr>() {
        return match sa.ip() {
            IpAddr::V4(v4) => {
                let [a, b, ..] = v4.octets();
                a == 100 && (64..128).contains(&b)
            }
            IpAddr::V6(v6) => v6.segments()[..3] == [0xfd7a, 0x115c, 0xa1e0],
        };
    }
    let Some((host, port)) = addr.rsplit_once(':') else {
        return false;
    };
    let host = host.strip_suffix('.').unwrap_or(host).to_ascii_lowercase();
    port.parse::<u16>().is_ok()
        && !host.contains(':')
        && host.len() > ".ts.net".len()
        && host.ends_with(".ts.net")
}

/// The address a candidate dials (`tailnet:` taken off).
pub fn plain(addr: &str) -> &str {
    addr.strip_prefix(PREFIX).unwrap_or(addr)
}

/// `candidates` and, while `node` runs, the `tailnet:` form of each tailnet
/// address among them (the race orders them: [`crate::conn::race_routes`]).
pub fn with_forms(candidates: &[String], node: Option<&Arc<dyn TailnetDialer>>) -> Vec<String> {
    let mut v = candidates.to_vec();
    if node.is_some_and(|n| n.running()) {
        v.extend(
            candidates
                .iter()
                .filter(|a| is_tailnet_address(a))
                .map(|a| format!("{PREFIX}{a}")),
        );
    }
    v
}

#[cfg(test)]
pub(crate) mod fake {
    //! A node played in memory: each dial is answered by `answer` (an
    //! in-memory stream, an error, or never), and every dial is recorded.

    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Mutex;

    pub(crate) type Answer = Arc<dyn Fn(&str) -> DialFuture + Send + Sync>;

    pub(crate) struct FakeNode {
        pub(crate) running: AtomicBool,
        pub(crate) dials: Mutex<Vec<(String, Duration)>>,
        pub(crate) answer: Answer,
    }

    impl std::fmt::Debug for FakeNode {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("FakeNode")
        }
    }

    impl FakeNode {
        pub(crate) fn new(running: bool, answer: Answer) -> Arc<FakeNode> {
            Arc::new(FakeNode {
                running: AtomicBool::new(running),
                dials: Mutex::new(Vec::new()),
                answer,
            })
        }

        /// A node whose every dial fails with `not_running`.
        pub(crate) fn refusing(running: bool) -> Arc<FakeNode> {
            FakeNode::new(
                running,
                Arc::new(|_| Box::pin(async { Err(io::Error::other("not_running")) })),
            )
        }

        pub(crate) fn dialled(&self) -> Vec<String> {
            self.dials
                .lock()
                .unwrap()
                .iter()
                .map(|(a, _)| a.clone())
                .collect()
        }
    }

    impl TailnetDialer for FakeNode {
        fn running(&self) -> bool {
            self.running.load(Ordering::SeqCst)
        }

        fn dial(&self, addr: &str, timeout: Duration) -> DialFuture {
            self.dials.lock().unwrap().push((addr.to_owned(), timeout));
            (self.answer)(addr)
        }
    }

    pub(crate) fn dialer(n: &Arc<FakeNode>) -> Option<Arc<dyn TailnetDialer>> {
        Some(n.clone() as Arc<dyn TailnetDialer>)
    }
}

#[cfg(test)]
mod tests {
    use super::fake::*;
    use super::*;

    #[test]
    fn which_addresses_are_in_a_tailnet() {
        for yes in [
            "100.64.0.7:7443",
            "100.127.255.254:7443",
            "100.100.100.100:1",
            "[fd7a:115c:a1e0::7]:7443",
            "[FD7A:115C:A1E0:ab12::1]:7443",
            "machine-a.example.ts.net:7443",
            "MACHINE-A.Example.TS.NET:7443",
            "machine-a.example.ts.net.:7443",
        ] {
            assert!(is_tailnet_address(yes), "{yes}");
        }
        for no in [
            "100.63.255.255:7443",
            "100.128.0.1:7443",
            "192.0.2.4:7443",
            "10.0.0.7:7443",
            "[fd7a:115c:a1e1::7]:7443",
            "[fd7a:115c::7]:7443",
            "machine-a.local:7443",
            "machine-a.example.ts.net",
            "machine-a.example.ts.net:port",
            "ts.net:7443",
            "machine-a.ts.network:7443",
            "100.64.0.7",
            "unix:/Users/example/hub.sock",
            "relay:wss://relay.example.com#0123456789abcdef0123456789abcdef",
            "tailnet:100.64.0.7:7443",
            "fd7a:115c:a1e0::7:7443",
        ] {
            assert!(!is_tailnet_address(no), "{no}");
        }
        assert_eq!(plain("tailnet:100.64.0.7:7443"), "100.64.0.7:7443");
        assert_eq!(plain("192.0.2.4:7443"), "192.0.2.4:7443");
    }

    /// Only a running node adds forms, and only for tailnet addresses;
    /// without a node, or with one that is not running, the candidates are
    /// the addresses as they are.
    #[test]
    fn a_running_node_adds_a_form_for_each_tailnet_address() {
        let addrs: Vec<String> = [
            "192.0.2.4:7443",
            "100.64.0.7:7443",
            "machine-a.example.ts.net:7443",
            "relay:wss://relay.example.com#0123456789abcdef0123456789abcdef",
        ]
        .map(String::from)
        .to_vec();
        assert_eq!(with_forms(&addrs, None), addrs);
        let node = FakeNode::refusing(false);
        assert_eq!(with_forms(&addrs, dialer(&node).as_ref()), addrs);
        node.running
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let mut want = addrs.clone();
        want.push("tailnet:100.64.0.7:7443".into());
        want.push("tailnet:machine-a.example.ts.net:7443".into());
        assert_eq!(with_forms(&addrs, dialer(&node).as_ref()), want);
        assert!(node.dialled().is_empty(), "classifying dials nothing");
    }
}

#[cfg(test)]
mod transport_tests {
    //! The transport end to end in memory: a hub played behind TLS on the
    //! far end of `tokio::io::duplex`, reached through a fake node. No
    //! socket and no network: in this crate's tests a plain tailnet address
    //! fails at once ([`crate::conn::dial_tcp`]), so only the node's forms
    //! reach the hub.

    use super::fake::*;
    use super::*;
    use crate::conn::{
        dial_direct, race_routes, Attempt, ConnectError, ConnectOptions, Connection,
    };
    use crate::invite::Invite;
    use serde_json::{json, Value};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::Mutex;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::sync::mpsc;
    use yahui_protocol::network::{LatencyKind, Meter};

    const TAILNET: &str = "100.64.0.7:7443";
    const FORM: &str = "tailnet:100.64.0.7:7443";
    const NAME: &str = "machine-a.example.ts.net:7443";
    const LAN: &str = "192.0.2.4:7443";
    const RELAY: &str = "relay:wss://relay.example.com#0123456789abcdef0123456789abcdef";

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    /// A hub played here: its TLS identity (pinned by SHA-256), and where
    /// every request it reads goes. As the hub does, it answers the first
    /// claim of its code (after `first_answer`: it records the device
    /// first) and refuses every later one at once (`used`). The first
    /// `lose` claims are lost on the way: their connection closes
    /// unanswered and the hub never sees them.
    struct Played {
        tls: Arc<rustls::ServerConfig>,
        sha256: String,
        seen: mpsc::UnboundedSender<Value>,
        claims: AtomicUsize,
        first_answer: Duration,
        lose: AtomicUsize,
    }

    fn played() -> (Arc<Played>, mpsc::UnboundedReceiver<Value>) {
        played_with(Duration::ZERO, 0)
    }

    fn played_with(
        first_answer: Duration,
        lose: usize,
    ) -> (Arc<Played>, mpsc::UnboundedReceiver<Value>) {
        use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
        let kp = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).unwrap();
        let cert = rcgen::CertificateParams::new(vec!["yahui-hub".to_owned()])
            .unwrap()
            .self_signed(&kp)
            .unwrap();
        let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(kp.serialize_der()));
        let tls = rustls::ServerConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![cert.der().clone()], key)
        .unwrap();
        let (tx, rx) = mpsc::unbounded_channel();
        let hub = Played {
            tls: Arc::new(tls),
            sha256: crate::conn::sha256_hex(cert.der()),
            seen: tx,
            claims: AtomicUsize::new(0),
            first_answer,
            lose: AtomicUsize::new(lose),
        };
        (Arc::new(hub), rx)
    }

    /// The hub's refusal of a code claimed before.
    fn used(req: &Value) -> Value {
        let e = yahui_protocol::ApiError::new(
            yahui_protocol::ApiErrorCode::PairingInvalid,
            "This pairing code was already used.",
            yahui_protocol::Retry::UserAction,
        )
        .with_details(serde_json::Map::from_iter([(
            "reason".into(),
            json!("used"),
        )]));
        json!({"jsonrpc": "2.0", "id": req["id"],
            "error": yahui_protocol::jsonrpc::RpcError::business(&e)})
    }

    /// The hub's answer: it lists its own machine (`transport: local`)
    /// and has a LAN and a tailnet address.
    fn answer(req: &Value) -> Value {
        let result = match req["method"].as_str() {
            Some("session.hello") => json!({"gateway_id": "gw_t", "addresses": [LAN, TAILNET]}),
            Some("machines.watch") => json!({"watch_id": "w1", "cache_epoch": "e1", "seq": "0",
                "snapshot": {"machines": [{"id": "m_1", "label": "machine-a", "transport": "local",
                    "enabled": true, "order": 0, "connection": "online", "last_error": null,
                    "protocols": {"catalog": 1}}]}}),
            Some("pairing.claim") => json!({"gateway_id": "gw_t", "device_id": "dev_2",
                "permission": "control", "addresses": [LAN, TAILNET], "hub_name": "machine-a"}),
            _ => json!({}),
        };
        json!({"jsonrpc": "2.0", "id": req["id"], "result": result})
    }

    impl Played {
        /// A running node whose every dial reaches this hub.
        fn node(self: &Arc<Self>) -> Arc<FakeNode> {
            let me = self.clone();
            FakeNode::new(
                true,
                Arc::new(move |_| {
                    let (near, far) = tokio::io::duplex(1 << 16);
                    tokio::spawn(me.clone().serve(far));
                    Box::pin(async move { Ok(Box::new(near) as Box<dyn Duplex>) })
                }),
            )
        }

        async fn serve(self: Arc<Self>, io: tokio::io::DuplexStream) {
            let Ok(tls) = tokio_rustls::TlsAcceptor::from(self.tls.clone())
                .accept(io)
                .await
            else {
                return;
            };
            let (mut rd, mut wr) = tokio::io::split(tls);
            loop {
                let mut h = [0u8; 4];
                if rd.read_exact(&mut h).await.is_err() {
                    return;
                }
                let mut b = vec![0u8; u32::from_be_bytes(h) as usize];
                if rd.read_exact(&mut b).await.is_err() {
                    return;
                }
                let req: Value = serde_json::from_slice(&b).unwrap();
                let claim = req["method"] == "pairing.claim";
                if claim
                    && self
                        .lose
                        .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
                        .is_ok()
                {
                    return;
                }
                let _ = self.seen.send(req.clone());
                let reply = if !claim {
                    answer(&req)
                } else if self.claims.fetch_add(1, Ordering::SeqCst) == 0 {
                    tokio::time::sleep(self.first_answer).await;
                    answer(&req)
                } else {
                    used(&req)
                };
                let a = serde_json::to_vec(&reply).unwrap();
                let _ = wr.write_all(&(a.len() as u32).to_be_bytes()).await;
                let _ = wr.write_all(&a).await;
            }
        }
    }

    fn invite(cert_sha256: &str) -> Invite {
        Invite {
            gateway_id: "gw_t".into(),
            addresses: vec![TAILNET.into()],
            cert_sha256: cert_sha256.into(),
            device_id: "dev_1".into(),
            device_key: crate::DeviceKey::generate().unwrap().to_base64(),
            permission: yahui_protocol::jsonrpc::Permission::Control,
            hub_name: String::new(),
            manager: String::new(),
            relay: None,
        }
    }

    /// Dialling with the node.
    fn through(node: &Arc<FakeNode>) -> ConnectOptions {
        ConnectOptions {
            tailnet: dialer(node),
            ..ConnectOptions::default()
        }
    }

    /// The played hub's pairing code for `addresses`.
    fn code(hub: &Played, addresses: &[&str]) -> yahui_protocol::pairing::PairingPayload {
        yahui_protocol::pairing::PairingPayload {
            gateway_id: "gw_t".into(),
            hub_name: "machine-a".into(),
            cert_sha256: hub.sha256.clone(),
            addresses: addresses.iter().map(|a| a.to_string()).collect(),
            code: "c0de".into(),
            expires_at_unix: 4_000_000_000,
            relay_url: String::new(),
            relay_ticket: String::new(),
        }
    }

    /// The claims the hub has seen so far.
    fn claims(seen: &mut mpsc::UnboundedReceiver<Value>) -> usize {
        std::iter::from_fn(|| seen.try_recv().ok())
            .filter(|v| v["method"] == "pairing.claim")
            .count()
    }

    async fn next_method(seen: &mut mpsc::UnboundedReceiver<Value>, method: &str) -> Value {
        let find = async {
            loop {
                let v = seen.recv().await.expect("the hub is gone");
                if v["method"] == method {
                    return v;
                }
            }
        };
        tokio::time::timeout(Duration::from_secs(10), find)
            .await
            .unwrap_or_else(|_| panic!("no {method}"))
    }

    /// Without the node the order is plain addresses, then the forms
    /// (direct candidates, 250 ms apart), then the relay after its delay;
    /// after a `tailnet` link the forms go first.
    #[tokio::test(start_paused = true)]
    async fn forms_follow_the_plain_addresses_or_go_first_after_a_tailnet_link() {
        // Given in any order.
        let cands = [RELAY, FORM, LAN, TAILNET].map(String::from);
        for (first, want) in [
            (None, [LAN, TAILNET, FORM, RELAY]),
            (Some("tailnet"), [FORM, LAN, TAILNET, RELAY]),
        ] {
            let started = Arc::new(Mutex::new(Vec::new()));
            let (s, t0) = (started.clone(), tokio::time::Instant::now());
            let r = race_routes(
                &cands,
                ms(250),
                ms(1500),
                first,
                Duration::from_secs(5),
                move |a| -> Attempt<()> {
                    s.lock().unwrap().push((a, t0.elapsed()));
                    Box::pin(std::future::pending())
                },
            )
            .await;
            assert!(r.is_err());
            let got = started.lock().unwrap().clone();
            let order: Vec<&str> = got.iter().map(|(a, _)| a.as_str()).collect();
            assert_eq!(order, want, "first {first:?}");
            let at: Vec<Duration> = got.iter().map(|(_, t)| *t).collect();
            assert_eq!(at, [ms(0), ms(250), ms(500), ms(1500)], "first {first:?}");
        }
    }

    /// A name the system cannot resolve: its plain attempt fails at the
    /// lookup and its form starts at once; a lookup that hangs holds the
    /// form back by the spacing, no longer.
    #[tokio::test(start_paused = true)]
    async fn a_failed_lookup_lets_the_form_start_at_once() {
        let cands = [NAME.to_owned(), format!("{PREFIX}{NAME}")];
        for (lookup, form_at) in [(ms(10), ms(10)), (ms(5000), ms(250))] {
            let t0 = tokio::time::Instant::now();
            let started = race_routes(
                &cands,
                ms(250),
                ms(1500),
                None,
                Duration::from_secs(5),
                move |a| -> Attempt<Duration> {
                    Box::pin(async move {
                        if a.starts_with(PREFIX) {
                            return Ok(t0.elapsed());
                        }
                        tokio::time::sleep(lookup).await;
                        Err(ConnectError::Io(format!(
                            "{a}: nodename nor servname provided"
                        )))
                    })
                },
            )
            .await
            .unwrap();
            assert_eq!(started, form_at, "lookup {lookup:?}");
        }
    }

    /// A form's failure (`not_a_peer`) does not hide what the plain
    /// address said, whichever came last; a wrong certificate through the
    /// node still beats plain unreachability; and `not_a_peer` is not
    /// final: the next candidate runs.
    #[tokio::test(start_paused = true)]
    async fn a_forms_failure_does_not_hide_the_plain_addresss() {
        let refused = || ConnectError::Io(format!("{TAILNET}: Connection refused"));
        let not_a_peer = || ConnectError::Io(format!("{TAILNET} through the tailnet: not_a_peer"));
        let cands = [TAILNET.to_owned(), FORM.to_owned()];
        for form_fails_first in [true, false] {
            let e = race_routes(
                &cands,
                ms(250),
                ms(0),
                None,
                Duration::from_secs(5),
                move |a| -> Attempt<()> {
                    Box::pin(async move {
                        let form = a.starts_with(PREFIX);
                        tokio::time::sleep(ms(if form == form_fails_first { 10 } else { 400 }))
                            .await;
                        Err(if form { not_a_peer() } else { refused() })
                    })
                },
            )
            .await
            .unwrap_err();
            assert!(
                e.to_string().contains("Connection refused"),
                "{form_fails_first}: {e}"
            );
        }
        let e = race_routes(
            &cands,
            ms(250),
            ms(0),
            None,
            Duration::from_secs(5),
            move |a| -> Attempt<()> {
                Box::pin(async move {
                    let form = a.starts_with(PREFIX);
                    tokio::time::sleep(ms(if form { 10 } else { 400 })).await;
                    Err(if form {
                        ConnectError::Tls(
                            "invalid peer certificate: ApplicationVerificationFailure".into(),
                        )
                    } else {
                        refused()
                    })
                })
            },
        )
        .await
        .unwrap_err();
        assert!(e.is_identity_mismatch(), "{e}");
        let won = race_routes(
            &[LAN.to_owned(), FORM.to_owned()],
            ms(250),
            ms(0),
            Some("tailnet"),
            Duration::from_secs(5),
            move |a| -> Attempt<String> {
                Box::pin(async move {
                    if a.starts_with(PREFIX) {
                        Err(not_a_peer())
                    } else {
                        Ok(a)
                    }
                })
            },
        )
        .await
        .unwrap();
        assert_eq!(won, LAN);
    }

    /// A paired hub through the node: the link's route word is `tailnet`
    /// and its address the plain one; the probe that leaves the relay
    /// (`connect_direct`) dials the form too. Each dial gets the attempt's
    /// timeout.
    #[tokio::test]
    async fn a_paired_hub_is_reached_through_the_node() {
        let (hub, mut seen) = played();
        let node = hub.node();
        let inv = invite(&hub.sha256);
        let opts = through(&node);
        let (conn, _notes) = Connection::connect(&inv, &opts).await.unwrap();
        assert_eq!((conn.route(), conn.address()), ("tailnet", TAILNET));
        assert!(!conn.is_relayed());
        let (rx, tx) = conn.wire();
        assert!(rx > 0 && tx > 0, "TLS records counted");
        assert_eq!(
            next_method(&mut seen, "session.hello").await["params"]["device_id"],
            "dev_1"
        );
        let meter = Arc::new(Meter::new(LatencyKind::RoundTrip));
        let (conn, _notes) = Connection::connect_direct(&inv, &opts, meter)
            .await
            .unwrap();
        assert_eq!((conn.route(), conn.address()), ("tailnet", TAILNET));
        let dials = node.dials.lock().unwrap().clone();
        assert_eq!(
            dials,
            [
                (TAILNET.to_owned(), opts.timeout),
                (TAILNET.to_owned(), opts.timeout)
            ]
        );
    }

    /// Pairing through the node: the claim goes over it, and the
    /// credential keeps plain addresses only.
    #[tokio::test]
    async fn a_pairing_goes_through_the_node() {
        let (hub, mut seen) = played();
        let node = hub.node();
        let key = crate::DeviceKey::generate().unwrap();
        let inv = crate::pair::pair_with_key(
            &code(&hub, &[TAILNET]),
            &key,
            "phone",
            "iPhone",
            &through(&node),
        )
        .await
        .unwrap();
        assert_eq!(
            next_method(&mut seen, "pairing.claim").await["params"]["code"],
            "c0de"
        );
        assert_eq!(node.dialled(), [TAILNET]);
        assert_eq!(inv.addresses, [LAN, TAILNET]);
        assert!(!serde_json::to_string(&inv).unwrap().contains(PREFIX));
    }

    /// Two routes reach the same hub (its address and its name, each
    /// through the node, 250 ms apart): only the connections race, and the
    /// code is claimed once, on the winner. The hub answers that claim
    /// after a while and refuses any other at once, so a claim on the
    /// slower route as well would fail the pairing although the hub
    /// recorded the device.
    #[tokio::test]
    async fn two_routes_to_one_hub_claim_its_code_once() {
        let (hub, mut seen) = played_with(ms(1000), 0);
        let node = hub.node();
        let key = crate::DeviceKey::generate().unwrap();
        let inv = crate::pair::pair_with_key(
            &code(&hub, &[TAILNET, NAME]),
            &key,
            "phone",
            "iPhone",
            &through(&node),
        )
        .await
        .unwrap();
        assert_eq!(inv.device_id, "dev_2");
        assert_eq!(node.dialled()[0], TAILNET);
        assert_eq!(claims(&mut seen), 1);
        assert_eq!(hub.claims.load(Ordering::SeqCst), 1);
    }

    /// A claim lost on the way (its connection closes unanswered: not a
    /// refusal) goes to the next route, which pairs.
    #[tokio::test]
    async fn a_claim_lost_on_the_way_goes_to_the_next_route() {
        let (hub, mut seen) = played_with(Duration::ZERO, 1);
        let node = hub.node();
        let key = crate::DeviceKey::generate().unwrap();
        let inv = crate::pair::pair_with_key(
            &code(&hub, &[TAILNET, NAME]),
            &key,
            "phone",
            "iPhone",
            &through(&node),
        )
        .await
        .unwrap();
        assert_eq!(inv.device_id, "dev_2");
        assert_eq!(node.dialled(), [TAILNET, NAME]);
        assert_eq!(claims(&mut seen), 1);
    }

    /// A refusal on the route that won ends the pairing: no other route
    /// claims the code again.
    #[tokio::test]
    async fn a_refused_claim_is_not_tried_on_another_route() {
        let (hub, mut seen) = played();
        hub.claims.store(1, Ordering::SeqCst);
        let node = hub.node();
        let key = crate::DeviceKey::generate().unwrap();
        let e = crate::pair::pair_with_key(
            &code(&hub, &[TAILNET, NAME]),
            &key,
            "phone",
            "iPhone",
            &through(&node),
        )
        .await
        .unwrap_err();
        assert_eq!(e, crate::pair::PairError::Invalid("used".into()));
        assert_eq!(node.dialled(), [TAILNET]);
        assert_eq!(claims(&mut seen), 1);
    }

    /// A client on the node: its link is `tailnet` at the plain address,
    /// the machine is `direct`, the hub is told the route it is told for a
    /// direct link, and the kept credential has no form.
    #[tokio::test]
    async fn a_client_on_the_node_has_a_tailnet_link_and_a_direct_machine() {
        let (hub, mut seen) = played();
        let node = hub.node();
        let c = crate::Client::start(
            vec![invite(&hub.sha256)],
            crate::ClientOptions {
                connect: through(&node),
                ..crate::ClientOptions::default()
            },
        );
        let route = c
            .wait_for(Duration::from_secs(10), |c| {
                c.machines()
                    .first()
                    .filter(|m| m.reachable)
                    .map(|m| m.route)
            })
            .await;
        assert_eq!(route, Some(Some(crate::route::RouteKind::Direct)));
        let links = c.net_links();
        assert_eq!(links.slots[0].route.as_deref(), Some("tailnet"));
        assert_eq!(links.slots[0].address.as_deref(), Some(TAILNET));
        assert_eq!(
            links.machines[0].route.as_ref().map(|r| r.kind.as_str()),
            Some("direct")
        );
        let link = c
            .net_events(0)
            .into_iter()
            .find(|e| e.kind == crate::probe::NetEventKind::Link);
        assert_eq!(
            link.and_then(|e| e.to).map(|r| (r.kind, r.address)),
            Some(("tailnet".into(), Some(TAILNET.into())))
        );
        // The first report may come before the route was selected.
        let mut routes = next_method(&mut seen, "device.routes").await;
        while routes["params"]["routes"] == json!([]) {
            routes = next_method(&mut seen, "device.routes").await;
        }
        assert_eq!(
            routes["params"]["routes"],
            json!([{"machine_id": "m_1", "route": "direct", "gateway_id": "gw_t", "address": TAILNET}])
        );
        assert_eq!(c.hub_invite(0).unwrap().addresses, [TAILNET, LAN]);
        assert!(!serde_json::to_string(&c.hub_invites())
            .unwrap()
            .contains(PREFIX));
        c.shutdown();
    }

    struct Flag(Arc<AtomicBool>);

    impl Drop for Flag {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    /// A node whose dials never end, and whether a dial was dropped.
    fn hanging() -> (Arc<FakeNode>, Arc<AtomicBool>) {
        let dropped = Arc::new(AtomicBool::new(false));
        let d = dropped.clone();
        let node = FakeNode::new(
            true,
            Arc::new(move |_| {
                let flag = Flag(d.clone());
                Box::pin(async move {
                    let _flag = flag;
                    std::future::pending().await
                })
            }),
        );
        (node, dropped)
    }

    /// A dial is abandoned with its attempt: when the attempt times out,
    /// and when the whole connect is given up.
    #[tokio::test(start_paused = true)]
    async fn a_dial_is_abandoned_when_its_attempt_is_dropped() {
        let (node, dropped) = hanging();
        let opts = ConnectOptions {
            timeout: ms(500),
            ..through(&node)
        };
        let o = opts.clone();
        let e = race_routes(
            &[FORM.to_owned()],
            ms(250),
            ms(0),
            None,
            opts.timeout,
            move |a| -> Attempt<()> {
                let o = o.clone();
                Box::pin(async move { dial_direct(&a, &o).await.map(|_| ()) })
            },
        )
        .await
        .unwrap_err();
        assert!(e.to_string().contains("timed out"), "{e}");
        tokio::task::yield_now().await;
        assert!(
            dropped.load(Ordering::SeqCst),
            "the dial outlived its attempt"
        );
        assert_eq!(node.dials.lock().unwrap()[0], (TAILNET.to_owned(), ms(500)));

        let (node, dropped) = hanging();
        let inv = invite(&"00".repeat(32));
        let opts = through(&node);
        let gave_up = tokio::time::timeout(ms(100), Connection::connect(&inv, &opts)).await;
        assert!(gave_up.is_err());
        for _ in 0..10 {
            tokio::task::yield_now().await;
        }
        assert!(
            dropped.load(Ordering::SeqCst),
            "the dial outlived the connect"
        );
        assert_eq!(node.dialled(), [TAILNET]);
    }
}
