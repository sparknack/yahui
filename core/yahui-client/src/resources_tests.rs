//! Synthetic framed hub responses for the optional machine resource RPC.
use super::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

async fn connected(reply: Option<Value>) -> Client {
    let (client_end, mut hub) = tokio::io::duplex(64 * 1024);
    tokio::spawn(async move {
        let mut len = [0u8; 4];
        while hub.read_exact(&mut len).await.is_ok() {
            let mut bytes = vec![0; u32::from_be_bytes(len) as usize];
            hub.read_exact(&mut bytes).await.unwrap();
            let req: Value = serde_json::from_slice(&bytes).unwrap();
            let mut response = json!({"jsonrpc":"2.0", "id":req["id"]});
            if req["method"] == "session.hello" {
                response["result"] = json!({"gateway_id":"gw"});
            } else if req["method"] == "machine.resources" {
                assert_eq!(req["params"]["machine_id"], "m-test");
                let Some(reply) = &reply else { continue };
                if reply.get("code").is_some() {
                    response["error"] = reply.clone();
                } else {
                    response["result"] = reply.clone();
                }
            } else {
                response["result"] = json!({});
            }
            let b = serde_json::to_vec(&response).unwrap();
            hub.write_all(&(b.len() as u32).to_be_bytes()).await.unwrap();
            hub.write_all(&b).await.unwrap();
        }
    });
    let invite = Invite::local("gw", std::path::Path::new("/nonexistent/hub.sock"));
    let meter = Arc::new(yahui_protocol::network::Meter::new(yahui_protocol::network::LatencyKind::RoundTrip));
    let (conn, _notes) = Connection::handshake(
        &invite, client_end, &ConnectOptions::default(), meter,
        "tls", "192.0.2.4:7443", crate::wire::WireCount::new(), None,
    ).await.unwrap();
    let c = Client::start(Vec::new(), ClientOptions::default());
    c.inner.st.lock().unwrap().hubs.push(HubSlot::new(invite));
    let gen = c.inner.hub_up(0, conn).unwrap();
    c.inner.hub_machines(0, gen, serde_json::from_value(json!({"machines":[{
        "id":"m-test", "label":"machine-a", "transport":"ssh", "enabled":true,
        "order":0, "connection":"online", "last_error":null,
        "protocols":{"catalog":1}, "upgrade_required":[]
    }]})).unwrap());
    c
}

#[tokio::test(start_paused = true)]
async fn stalled_resource_requests_stop_after_three_seconds() {
    let c = connected(None).await;
    let start = tokio::time::Instant::now();
    let result = tokio::time::timeout(Duration::from_secs(4), c.machine_resources(&"m-test".into())).await.unwrap();
    assert!(matches!(result, Err(CallError::Timeout(_))));
    assert_eq!(start.elapsed(), Duration::from_secs(3));
    c.shutdown();
}

#[tokio::test]
async fn older_sources_are_unsupported_not_offline() {
    let c = connected(Some(json!({"code":-32601,"message":"method not found"}))).await;
    assert!(c.machine_resources(&"m-test".into()).await.unwrap().is_none());
    assert!(c.route_conn(&"m-test".into()).is_some());
    c.shutdown();
}

#[tokio::test]
async fn resource_snapshot_is_routed_and_decoded() {
    let c = connected(Some(json!({"sampled_at_unix_ms":10,"sample_age_ms":100,
        "cpu_percent":null,"cpu_count":8,"memory_used_bytes":4,"memory_total_bytes":16}))).await;
    let s = c.machine_resources(&"m-test".into()).await.unwrap().unwrap();
    assert_eq!(s.cpu_percent, None);
    assert_eq!(s.memory_used_bytes, Some(4));
    assert_eq!(s.sample_age_ms, 100);
    c.shutdown();
}
