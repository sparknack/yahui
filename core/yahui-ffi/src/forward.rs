//! Port forwarding for Swift (docs/01-overview/01.06-forwarding.md).
//!
//! A click on a link in a message: `open_link(machine, url,
//! machine_is_local)` answers `AsIs { url }` (open it as written) or
//! `Forwarded { url, forward }` (open `url`: the same link on this
//! device's forward of the machine's port). On the Mac, open `url` in the
//! default browser; on the phone, in an in-app web view (the listener
//! lives in the app process). `forward_open` / `forward_list` /
//! `forward_stop` and `forward_events()` drive the forwards list. Forwards
//! live as long as the client and are not saved.
//!
//! Errors: `FfiError::Refused { code }` with `connection_refused`
//! ("Nothing is listening on box:3000"), `forbidden` (a read device),
//! `local_port_unavailable`, `resource_limit`, `protocol_unavailable`,
//! `connect_failed`, `invalid_port`; `FfiError::NoRoute` (machine offline).

use crate::client::{Stop, YahuiClient};
use crate::error::FfiError;
use crate::rt::Rt;
use std::sync::Arc;
use tokio::sync::broadcast;
use yahui_client::{
    plan_link, ForwardError, ForwardEvent, ForwardInfo, ForwardState, LinkOpen, LinkPlan,
};
use yahui_protocol::MachineId;

impl From<ForwardError> for FfiError {
    fn from(e: ForwardError) -> Self {
        match e {
            ForwardError::NoRoute(m) => FfiError::NoRoute {
                machine_id: m.to_string(),
            },
            ForwardError::Refused { code, message } => FfiError::Refused {
                code,
                message,
                retry: None,
            },
        }
    }
}

/// Where a forward is.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum ForwardStateRecord {
    /// Being made (listener bound, the machine's port being probed).
    Starting,
    /// Listening; a route reaches the machine.
    Active,
    /// Listening; no route now (open connections broke; new ones wait up
    /// to 10 s for a route).
    Reconnecting,
    /// Could not be made; `reason` is the error code. Opening it again
    /// (`forward_open`) retries.
    Failed { reason: String },
    /// Ended (stopped, machine removed, client shut down); gone from the list.
    Stopped,
}

fn state(s: &ForwardState) -> ForwardStateRecord {
    match s {
        ForwardState::Starting => ForwardStateRecord::Starting,
        ForwardState::Active => ForwardStateRecord::Active,
        ForwardState::Reconnecting => ForwardStateRecord::Reconnecting,
        ForwardState::Failed { reason } => ForwardStateRecord::Failed {
            reason: reason.clone(),
        },
        ForwardState::Stopped => ForwardStateRecord::Stopped,
    }
}

/// One forward as the forwards list shows it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ForwardRecord {
    pub id: String,
    pub machine_id: String,
    pub remote_port: u16,
    /// 0 while starting or when it failed before listening.
    pub local_port: u16,
    /// `http://localhost:<local_port>/` (empty without a listener).
    pub local_url: String,
    pub state: ForwardStateRecord,
    pub open_connections: u32,
    pub total_connections: u64,
    /// Machine → this device.
    pub bytes_in: u64,
    /// This device → machine.
    pub bytes_out: u64,
    /// The last error code (`connection_refused`, `runtime_offline`,
    /// `no_route`, `resource_limit`, `machine_removed`, …) and its message.
    pub last_error_code: Option<String>,
    pub last_error: Option<String>,
    pub created_ms: i64,
    pub last_used_ms: i64,
}

fn record(f: &ForwardInfo) -> ForwardRecord {
    ForwardRecord {
        id: f.id.clone(),
        machine_id: f.machine.to_string(),
        remote_port: f.remote_port,
        local_port: f.local_port,
        local_url: f.local_url.clone(),
        state: state(&f.state),
        open_connections: f.open_connections,
        total_connections: f.total_connections,
        bytes_in: f.bytes_in,
        bytes_out: f.bytes_out,
        last_error_code: f.last_error.as_ref().map(|e| e.code.clone()),
        last_error: f.last_error.as_ref().map(|e| e.message.clone()),
        created_ms: f.created_ms,
        last_used_ms: f.last_used_ms,
    }
}

/// What to do with a link (no forward made): `forward` false → open
/// `url` as written; true → it needs a forward of `remote_port`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct LinkPlanRecord {
    pub forward: bool,
    pub remote_port: Option<u16>,
    pub url: String,
}

/// What to open for a link.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum LinkOpenRecord {
    /// Open the link as written.
    AsIs { url: String },
    /// Open `url` (the link with this device's host and port).
    Forwarded { url: String, forward: ForwardRecord },
}

/// Whether `url`, a link in a message of a conversation on a machine
/// (`machine_is_local`: that machine is this device), needs a forward.
/// Loopback hosts (`localhost`, `*.localhost`, `127.0.0.1`, `0.0.0.0`,
/// `[::1]`, `[::]`) of `http`, `https`, `ws`, `wss` and bare
/// `localhost:3000/path` links of a remote machine do.
#[uniffi::export]
pub fn link_plan(url: String, machine_is_local: bool) -> LinkPlanRecord {
    match plan_link(&url, machine_is_local) {
        LinkPlan::AsIs => LinkPlanRecord {
            forward: false,
            remote_port: None,
            url,
        },
        LinkPlan::Forward(l) => LinkPlanRecord {
            forward: true,
            remote_port: Some(l.remote_port),
            url,
        },
    }
}

/// The rewritten link for a forward's local port (`link_plan` said
/// `forward`): scheme, userinfo, path, query and fragment as written,
/// host `localhost` (or `127.0.0.1` when written so). `None`: the link
/// needs no forward.
#[uniffi::export]
pub fn link_rewrite(url: String, local_port: u16) -> Option<String> {
    match plan_link(&url, false) {
        LinkPlan::Forward(l) => Some(l.url(local_port)),
        LinkPlan::AsIs => None,
    }
}

/// Forward changes: a state change at once, counts (connections, bytes)
/// at most twice a second. `close()` (or releasing it) ends it.
#[derive(uniffi::Object)]
pub struct ForwardFeed {
    rt: Arc<Rt>,
    rx: tokio::sync::Mutex<broadcast::Receiver<ForwardEvent>>,
    own: Stop,
    client_stop: Arc<Stop>,
}

/// One forward event.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum ForwardEventRecord {
    /// The forward now (state `Stopped`: it is gone from the list).
    Changed { forward: ForwardRecord },
    /// Events were missed: read `forward_list` again.
    Lagged { missed: u64 },
}

#[uniffi::export]
impl ForwardFeed {
    /// The next event; `None` once closed.
    pub async fn next(self: Arc<Self>) -> Option<ForwardEventRecord> {
        let rt = self.rt.clone();
        rt.run(async move {
            let mut rx = self.rx.lock().await;
            if self.own.is_set() || self.client_stop.is_set() {
                return None;
            }
            tokio::select! {
                _ = self.own.wait() => None,
                _ = self.client_stop.wait() => None,
                r = rx.recv() => match r {
                    Ok(ForwardEvent::Changed(f)) => Some(ForwardEventRecord::Changed { forward: record(&f) }),
                    Err(broadcast::error::RecvError::Lagged(n)) => Some(ForwardEventRecord::Lagged { missed: n }),
                    Err(broadcast::error::RecvError::Closed) => None,
                },
            }
        })
        .await
        .ok()
        .flatten()
    }

    /// Ends the feed; a pending `next` returns `None`.
    pub fn close(&self) {
        self.own.stop();
    }
}

#[uniffi::export]
impl YahuiClient {
    /// The forward of `remote_port` on a machine: the existing one, or a
    /// new local listener (`local_port`, else the remote port when it is
    /// free and nothing here serves it, else the next free one; ports
    /// below 1024 map to 10000 + port) after probing the machine's port.
    pub async fn forward_open(
        self: Arc<Self>,
        machine_id: String,
        remote_port: u16,
        local_port: Option<u16>,
    ) -> Result<ForwardRecord, FfiError> {
        let m = MachineId::from(machine_id);
        let c = self.inner_client().clone();
        let rt = self.rt().clone();
        let f = rt
            .run(async move { c.forward_open(&m, remote_port, local_port).await })
            .await??;
        Ok(record(&f))
    }

    /// Every forward (failed ones included).
    pub fn forward_list(&self) -> Vec<ForwardRecord> {
        self.inner_client().forwards().iter().map(record).collect()
    }

    /// Stops a forward (listener closed, open connections reset).
    /// `false`: no such forward.
    pub fn forward_stop(&self, id: String) -> bool {
        let _g = self.rt().handle().enter();
        self.inner_client().forward_stop(&id)
    }

    /// Forward changes for the forwards list.
    pub fn forward_events(&self) -> Arc<ForwardFeed> {
        Arc::new(ForwardFeed {
            rt: self.rt().clone(),
            rx: tokio::sync::Mutex::new(self.inner_client().subscribe_forwards()),
            own: Stop::default(),
            client_stop: self.stop_latch(),
        })
    }

    /// What to open for `url`, a link in a message of a conversation on
    /// `machine_id` (`machine_is_local`: that machine is this device):
    /// as is, or through the machine's forward of the link's port (made
    /// if needed). Never opens a service of this device instead: a failed
    /// forward is an error.
    pub async fn open_link(
        self: Arc<Self>,
        machine_id: String,
        url: String,
        machine_is_local: bool,
    ) -> Result<LinkOpenRecord, FfiError> {
        let m = MachineId::from(machine_id);
        let c = self.inner_client().clone();
        let rt = self.rt().clone();
        let r = rt
            .run(async move { c.open_link(&m, &url, machine_is_local).await })
            .await??;
        Ok(match r {
            LinkOpen::AsIs { url } => LinkOpenRecord::AsIs { url },
            LinkOpen::Forwarded { url, forward } => LinkOpenRecord::Forwarded {
                url,
                forward: record(&forward),
            },
        })
    }
}
