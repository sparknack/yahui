//! Latency traces (protocol/latency-traces.md, `yahui_client::trace`): the
//! Latency debug switch and the moments of a user action only the app sees.
//!
//! The app begins a trace when the user acts (`trace_begin`), passes its id
//! as `trace` to the calls the action makes (`submit`, `open_view`,
//! `command_resolve`, `watch_conversation`, and on a conversation
//! `send_prompt`, `send_prompt_with_attachments`, `stop`, `answer`,
//! `load_earlier`, `load_items`, `resolve`, `attach_file`, `attach_bytes`), notes what it
//! sees on the way (`trace_event`) and ends it (`trace_end`). Coming back to
//! the foreground, `trace_connect` makes the reconnect sequence part of the
//! trace. The record goes to the hub by itself. Off (the default), all of
//! this does nothing and nothing crosses the wire.

use crate::client::YahuiClient;
use std::time::Duration;
use yahui_protocol::trace::{TraceAction, TraceOutcome};
use yahui_protocol::TraceId;

#[uniffi::export]
impl YahuiClient {
    /// The Latency debug switch (`ClientConfig.latency_tracing` at the
    /// start). Off: no request carries a trace, nothing is recorded or
    /// sent, and open traces and unsent records are dropped.
    pub fn set_latency_tracing(&self, on: bool) {
        self.inner_client().tracer().set_enabled(on);
    }

    pub fn latency_tracing(&self) -> bool {
        self.inner_client().tracer().enabled()
    }

    /// How the records describe this device: `platform` (`mac`, `iphone`,
    /// `ipad`), `build` (the app's version and build as one word,
    /// `1.4.0-212`), `network` (`wifi`, `cellular`, `wired`, `other`; `None`
    /// when unknown). Call it again when the network changes.
    pub fn set_trace_device(&self, platform: String, build: String, network: Option<String>) {
        self.inner_client()
            .tracer()
            .set_device(&platform, &build, network.as_deref());
    }

    /// Begins a trace of the user action `action` (`message.send`,
    /// `tab.create`, `pane.open`, ...: protocol/latency-traces.md
    /// "Actions"), which started `started_ms_ago` ms ago (the tap). Returns
    /// its id, to pass as `trace` to the calls the action makes; `None` when
    /// tracing is off. It ends with `trace_end`, or as `timeout` past its
    /// time limit (60 s; `agent.start` 120 s; `attachment.upload` 300 s).
    pub fn trace_begin(&self, action: String, started_ms_ago: u64) -> Option<String> {
        self.inner_client()
            .tracer()
            .begin(
                TraceAction::from(action.as_str()),
                Duration::from_millis(started_ms_ago),
            )
            .map(|id| id.to_string())
    }

    /// A moment of the trace only the app sees, now: `shown`, `painted`,
    /// `cache_shown`, `connected`, `catalog`, `in_record`, `bound`,
    /// `launch.<state>`. Ignored when the trace is not open.
    pub fn trace_event(&self, trace: String, what: String) {
        self.inner_client().tracer().event(&TraceId::from(trace), &what);
    }

    /// Ends the trace: `outcome` `done`, `failed` or `cancelled` (the user
    /// left before the end); `end` the end word (`painted`, `shown`, ...),
    /// or the reason or error code of a failure. Its record goes to the hub
    /// that carried its first request, kept while that hub is not connected.
    pub fn trace_end(&self, trace: String, outcome: String, end: Option<String>) {
        self.inner_client().tracer().end(
            &TraceId::from(trace),
            TraceOutcome::from(outcome.as_str()),
            end.as_deref(),
        );
    }

    /// Until the trace ends, every request the library makes that is not
    /// part of another trace carries it: reconnecting (`session.hello`,
    /// the machine list), the watches made again, `network_changed`'s
    /// pings. For `app.foreground` (call it before `network_changed`).
    pub fn trace_connect(&self, trace: String) {
        self.inner_client().tracer().connect(&TraceId::from(trace));
    }

    /// The `app.cold_start` trace this client began at its start
    /// (`ClientConfig.cold_start_ms_ago` with `latency_tracing`), for its
    /// events and its end.
    pub fn cold_start_trace(&self) -> Option<String> {
        self.cold_start.as_ref().map(|id| id.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::records::{ClientConfig, Invite};
    use serde_json::{json, Value};
    use std::sync::Arc;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use yahui_protocol::trace::TraceRecord;

    async fn read_frame(s: &mut tokio::net::unix::OwnedReadHalf) -> Option<Value> {
        let mut h = [0u8; 4];
        s.read_exact(&mut h).await.ok()?;
        let mut b = vec![0u8; u32::from_be_bytes(h) as usize];
        s.read_exact(&mut b).await.ok()?;
        serde_json::from_slice(&b).ok()
    }

    fn fixture(rel: &str) -> Value {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../yahui-protocol/tests/fixtures/messages")
            .join(rel);
        serde_json::from_slice(&std::fs::read(p).unwrap()).unwrap()
    }

    /// A hub on a local socket (played here): the hello, the machine list
    /// of the protocol's fixture (`machine-1` online on the hub itself),
    /// `command.*` answered with a command record, anything else with
    /// `{}`. Every request it reads goes to `seen`.
    async fn hub(l: tokio::net::UnixListener, seen: tokio::sync::mpsc::UnboundedSender<Value>) {
        let mut conns = tokio::task::JoinSet::new();
        while let Ok((s, _)) = l.accept().await {
            let seen = seen.clone();
            conns.spawn(async move {
                let (mut rd, mut wr) = s.into_split();
                while let Some(v) = read_frame(&mut rd).await {
                    let method = v["method"].as_str().unwrap_or_default().to_owned();
                    let result = match method.as_str() {
                        "session.hello" => json!({"gateway_id": "gw"}),
                        "machines.watch" => fixture("machines_watch_response.json")["result"].clone(),
                        "trace.submit" => json!({"stored": true}),
                        m if m.starts_with("command.") => fixture("command_get_failed_response.json")["result"].clone(),
                        _ => json!({}),
                    };
                    let b = serde_json::to_vec(&json!({"jsonrpc": "2.0", "id": v["id"], "result": result})).unwrap();
                    let _ = seen.send(v);
                    if wr.write_all(&(b.len() as u32).to_be_bytes()).await.is_err() || wr.write_all(&b).await.is_err() {
                        return;
                    }
                }
            });
        }
    }

    async fn next(seen: &mut tokio::sync::mpsc::UnboundedReceiver<Value>, method: &str) -> Value {
        loop {
            let v = tokio::time::timeout(Duration::from_secs(10), seen.recv())
                .await
                .unwrap_or_else(|_| panic!("{method} in time"))
                .unwrap();
            if v["method"] == method {
                return v;
            }
        }
    }

    fn invite(path: &std::path::Path) -> Invite {
        Invite {
            gateway_id: "gw".into(),
            addresses: vec![format!("unix:{}", path.display())],
            cert_sha256: String::new(),
            device_id: "local-owner".into(),
            device_key: String::new(),
            permission: "control".into(),
            hub_name: String::new(),
            manager: String::new(),
            relay_url: String::new(),
            relay_token: String::new(),
            relay_id: String::new(),
        }
    }

    /// The exposed calls: the switch (off by default: no trace begins and
    /// the call carries nothing), a traced call (`command_resolve`) that
    /// carries the trace, the app's event and end, and the record the hub
    /// gets (checked, words only, with the route to the machine). A client
    /// started with `cold_start_ms_ago` traces its hello and machine list
    /// as `app.cold_start`.
    #[test]
    fn the_exposed_calls_trace_an_action_end_to_end() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let path = std::env::temp_dir().join(format!("yahui-ffi-trace-{}.sock", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let (seen_tx, mut seen) = tokio::sync::mpsc::unbounded_channel();
        let l = {
            let _g = rt.enter();
            tokio::net::UnixListener::bind(&path).unwrap()
        };
        rt.spawn(hub(l, seen_tx));

        let c: Arc<YahuiClient> = YahuiClient::from_invites(vec![invite(&path)], ClientConfig::default()).unwrap();
        assert!(!c.latency_tracing());
        assert_eq!(c.cold_start_trace(), None);
        assert_eq!(c.trace_begin("request.answer".into(), 0), None);
        rt.block_on(async {
            c.wait_discovery().await.unwrap();
            c.command_resolve("machine-1".into(), "cmd-1b2c".into(), None).await.unwrap();
            let v = next(&mut seen, "command.resolve").await;
            assert!(v.get("trace").is_none());
        });

        c.set_latency_tracing(true);
        c.set_trace_device("ipad".into(), "1.4.0-212".into(), Some("wifi".into()));
        let id = c.trace_begin("request.answer".into(), 20).expect("on");
        assert!(TraceId::from(id.as_str()).is_valid());
        rt.block_on(async {
            c.command_resolve("machine-1".into(), "cmd-1b2c".into(), Some(id.clone())).await.unwrap();
            let v = next(&mut seen, "command.resolve").await;
            assert_eq!(v["trace"], json!(id));
        });
        c.trace_event(id.clone(), "shown".into());
        c.trace_end(id.clone(), "done".into(), Some("gone".into()));
        let r: TraceRecord = rt.block_on(async {
            serde_json::from_value(next(&mut seen, "trace.submit").await["params"].clone()).unwrap()
        });
        assert_eq!(r.check(), Ok(()));
        assert_eq!((r.id.as_str(), r.action.as_str(), r.outcome.as_str(), r.end.as_deref()), (id.as_str(), "request.answer", "done", Some("gone")));
        assert!(r.ms >= 20);
        assert_eq!(r.client.platform, "ipad");
        assert_eq!(r.client.network.as_deref(), Some("wifi"));
        assert_eq!(r.client.route, "local_socket");
        assert_eq!(r.client.machine_route.as_deref(), Some("direct"));
        assert_eq!(r.requests.len(), 1);
        assert_eq!((r.requests[0].method.as_str(), r.requests[0].result.as_deref()), ("command.resolve", Some("failed")));
        assert_eq!(r.events.len(), 1);
        {
            let _g = rt.handle().enter();
            c.shutdown();
        }
        drop(c);

        // The cold start: traced from before the dial.
        let config = ClientConfig {
            latency_tracing: true,
            cold_start_ms_ago: Some(50),
            ..ClientConfig::default()
        };
        let c = YahuiClient::from_invites(vec![invite(&path)], config).unwrap();
        let cold = c.cold_start_trace().expect("begun at the start");
        rt.block_on(async {
            let hello = next(&mut seen, "session.hello").await;
            assert_eq!(hello["trace"], json!(cold));
            c.wait_discovery().await.unwrap();
        });
        c.set_trace_device("mac".into(), "1.4.0-212".into(), None);
        c.trace_end(cold.clone(), "done".into(), Some("painted".into()));
        let r: TraceRecord = rt.block_on(async {
            serde_json::from_value(next(&mut seen, "trace.submit").await["params"].clone()).unwrap()
        });
        assert_eq!((r.id.as_str(), r.action.as_str()), (cold.as_str(), "app.cold_start"));
        assert_eq!(r.check(), Ok(()));
        let methods: Vec<&str> = r.requests.iter().map(|q| q.method.as_str()).collect();
        assert_eq!(&methods[..2], ["session.hello", "machines.watch"]);
        assert!(r.requests[0].sent_ms >= 50, "from the process start");
        {
            let _g = rt.handle().enter();
            c.shutdown();
        }
        drop(c);
        rt.shutdown_background();
        let _ = std::fs::remove_file(&path);
    }
}
