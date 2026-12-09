//! A hub in this process with its owner connection (pairing and exposure tests).
#![allow(dead_code)]

use serde_json::json;
use serde_json::Value;
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use yahui_client::conn::{ConnectOptions, Connection};
use yahui_client::Invite;
use yahui_hub::{Hub, HubConfig};

pub const T: Duration = Duration::from_secs(10);

pub struct TestHub {
    pub _dir: tempfile::TempDir,
    pub hub: Arc<Hub>,
    pub owner: Arc<Connection>,
    pub ips: Arc<Mutex<Vec<IpAddr>>>,
    pub _notes: tokio::sync::mpsc::UnboundedReceiver<Value>,
}

impl TestHub {
    pub async fn start() -> TestHub {
        Self::start_with(|_| {}).await
    }

    pub async fn start_with(tune: impl FnOnce(&mut HubConfig)) -> TestHub {
        let dir = tempfile::Builder::new().prefix("ypair").tempdir().unwrap();
        let ips: Arc<Mutex<Vec<IpAddr>>> = Arc::new(Mutex::new(vec!["127.0.0.1".parse().unwrap()]));
        let sock = dir.path().join("run/hub.sock");
        let mut cfg = HubConfig::new(dir.path().join("hub"), "127.0.0.1:0".parse().unwrap());
        cfg.listen = None;
        cfg.listen_settings = true;
        cfg.listen_unix = Some(sock.clone());
        cfg.offer_loopback = true;
        cfg.address_poll = Duration::from_millis(100);
        cfg.hub_name = "Desk Mac".into();
        cfg.version = "9.9.9 (test)".into();
        let ips2 = ips.clone();
        cfg.interface_ips = Arc::new(move || ips2.lock().unwrap().clone());
        tune(&mut cfg);
        let hub = Hub::new(cfg).unwrap();
        let h2 = hub.clone();
        tokio::spawn(async move { h2.run().await.unwrap() });
        let invite = Invite::local(hub.store().gateway_id(), &sock);
        let deadline = tokio::time::Instant::now() + T;
        let (owner, notes) = loop {
            match Connection::connect(&invite, &ConnectOptions::default()).await {
                Ok(c) => break c,
                Err(_) if tokio::time::Instant::now() < deadline => {
                    tokio::time::sleep(Duration::from_millis(20)).await
                }
                Err(e) => panic!("owner connect: {e}"),
            }
        };
        TestHub {
            _dir: dir,
            hub,
            owner,
            ips,
            _notes: notes,
        }
    }

    pub async fn call(
        &self,
        method: &str,
        params: Value,
    ) -> Result<Value, yahui_client::CallError> {
        self.owner.request(method, params).await
    }

    pub async fn listen(&self, on: bool) -> Value {
        self.call("hub.set_listening", json!({"enabled": on, "port": 0}))
            .await
            .unwrap()
    }

    /// Opens a pairing window; returns (pairing id, payload text).
    pub async fn start_pairing(&self, permission: &str, ttl: Option<u64>) -> (String, String) {
        let mut p = json!({"permission": permission});
        if let Some(t) = ttl {
            p["ttl_secs"] = json!(t);
        }
        let r = self.call("pairing.start", p).await.unwrap();
        (
            r["pairing_id"].as_str().unwrap().into(),
            r["payload"].as_str().unwrap().into(),
        )
    }

    pub async fn devices(&self) -> Vec<Value> {
        self.call("devices.list", json!({})).await.unwrap()["devices"]
            .as_array()
            .unwrap()
            .clone()
    }
}

pub fn opts() -> ConnectOptions {
    ConnectOptions {
        timeout: Duration::from_secs(3),
        stagger: Duration::from_millis(100),
        ..ConnectOptions::default()
    }
}

pub async fn wait_for(what: &str, mut f: impl FnMut() -> bool) {
    let deadline = tokio::time::Instant::now() + T;
    while !f() {
        assert!(tokio::time::Instant::now() < deadline, "timed out: {what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}
