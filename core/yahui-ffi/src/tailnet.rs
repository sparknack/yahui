//! The device's own Tailscale node for Swift (docs/02-gateway/02.09): its
//! life and state, and the dialer every [`crate::YahuiClient`] and every
//! pairing uses for the `tailnet:` candidates. One node per process; the
//! iOS build has it (feature `tailnet`), others report it not available.

use crate::error::FfiError;
use std::sync::Arc;
use std::time::Duration;
use yahui_client::conn::Duplex;
use yahui_client::tailnet::{DialFuture, TailnetDialer};

/// How long `tailnet_next_status` waits for a change before it returns
/// the status as it is.
const NEXT_STATUS_WAIT: Duration = Duration::from_secs(30);

/// The node's status.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TailnetStatus {
    /// Bumped on every change; pass it to `tailnet_next_status`.
    pub seq: i64,
    /// `off`, `starting`, `needs_login`, `needs_approval` or `running`.
    pub state: String,
    /// The sign-in URL while `needs_login`.
    pub auth_url: String,
    /// While `running`: the tailnet's name, this device's name in it and
    /// its addresses.
    pub tailnet: String,
    pub name: String,
    pub addresses: Vec<String>,
    /// When the node key expires (RFC 3339); none when it does not.
    pub key_expiry: Option<String>,
    /// The node's own last failure; empty when none.
    pub error: String,
}

impl From<yahui_tailnet::Status> for TailnetStatus {
    fn from(s: yahui_tailnet::Status) -> Self {
        TailnetStatus {
            seq: s.seq,
            state: s.state.as_str().to_owned(),
            auth_url: s.auth_url,
            tailnet: s.tailnet,
            name: s.name,
            addresses: s.addresses,
            key_expiry: s.key_expiry,
            error: s.error,
        }
    }
}

fn failed(e: yahui_tailnet::Error) -> FfiError {
    FfiError::Internal { message: e.0 }
}

/// The process's node as the client library dials through it.
#[derive(Debug)]
struct Node;

impl TailnetDialer for Node {
    fn running(&self) -> bool {
        yahui_tailnet::status().state == yahui_tailnet::State::Running
    }

    fn dial(&self, addr: &str, timeout: Duration) -> DialFuture {
        let addr = addr.to_owned();
        Box::pin(async move {
            let s = yahui_tailnet::dial(&addr, timeout).await?;
            Ok(Box::new(s) as Box<dyn Duplex>)
        })
    }
}

/// The dialer of clients and pairings: the node when this build has one.
pub(crate) fn dialer() -> Option<Arc<dyn TailnetDialer>> {
    yahui_tailnet::available().then(|| Arc::new(Node) as Arc<dyn TailnetDialer>)
}

/// Whether this build has the node (the iOS app's does).
#[uniffi::export]
pub fn tailnet_available() -> bool {
    yahui_tailnet::available()
}

/// Starts the node: its state in `dir` (made by the app), named
/// `hostname` in the tailnet, against `control_url` (empty: Tailscale's).
/// Nothing happens when it is already started. Runs on a thread of its
/// own, never on the caller's.
#[uniffi::export]
pub async fn tailnet_start(
    dir: String,
    hostname: String,
    control_url: String,
) -> Result<(), FfiError> {
    yahui_tailnet::start(&dir, &hostname, &control_url)
        .await
        .map_err(failed)
}

/// Stops the node at once (closed in the background); its identity stays.
#[uniffi::export]
pub fn tailnet_stop() {
    yahui_tailnet::stop()
}

/// The node's status now.
#[uniffi::export]
pub fn tailnet_status() -> TailnetStatus {
    yahui_tailnet::status().into()
}

/// The status once its `seq` differs from `seen`, or after about 30 s as
/// it is; never at once with `seen` as its `seq`. Waits on a thread of its
/// own, never on the caller's; a stop of the node answers at once.
#[uniffi::export]
pub async fn tailnet_next_status(seen: i64) -> TailnetStatus {
    yahui_tailnet::next_status(seen, NEXT_STATUS_WAIT)
        .await
        .into()
}

/// Asks for a new sign-in URL (it appears in the status). Runs on a thread
/// of its own, never on the caller's.
#[uniffi::export]
pub async fn tailnet_login() -> Result<(), FfiError> {
    yahui_tailnet::login().await.map_err(failed)
}

/// Logs the node out of the tailnet (it returns to `needs_login`). Talks
/// to the control server, up to 20 s; runs on a thread of its own, never
/// on the caller's.
#[uniffi::export]
pub async fn tailnet_logout() -> Result<(), FfiError> {
    yahui_tailnet::logout().await.map_err(failed)
}

/// The app is back in the foreground or the network path changed: the
/// node rebinds its sockets and looks at the links again (call it before
/// `YahuiClient::network_changed`).
#[uniffi::export]
pub fn tailnet_wake() {
    yahui_tailnet::wake()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A build without the node: not available, `off`, nothing to start,
    /// and clients and pairings get no dialer.
    #[cfg(not(feature = "tailnet"))]
    #[test]
    fn without_the_node_nothing_runs() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        assert!(!tailnet_available());
        assert!(dialer().is_none());
        let off = tailnet_status();
        assert_eq!((off.seq, off.state.as_str()), (0, "off"));
        assert!(off.addresses.is_empty() && off.key_expiry.is_none());
        let e = rt.block_on(tailnet_start(
            "/Users/example/tailnet".into(),
            "yahui-phone".into(),
            String::new(),
        ));
        assert!(
            matches!(e, Err(FfiError::Internal { message }) if message == yahui_tailnet::NOT_AVAILABLE)
        );
        assert!(rt.block_on(tailnet_login()).is_err() && rt.block_on(tailnet_logout()).is_err());
        tailnet_wake();
        tailnet_stop();
        // Another sequence than the status's returns at once.
        let t0 = std::time::Instant::now();
        let s = rt.block_on(tailnet_next_status(7));
        assert_eq!(s, off);
        assert!(t0.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn the_status_crosses_as_words() {
        let s = TailnetStatus::from(yahui_tailnet::Status::parse(
            r#"{"seq": 9, "state": "needs_approval", "tailnet": "example.ts.net",
                "addresses": ["100.64.0.7"], "key_expiry": "2027-06-01T00:00:00Z"}"#,
        ));
        assert_eq!(
            s,
            TailnetStatus {
                seq: 9,
                state: "needs_approval".into(),
                auth_url: String::new(),
                tailnet: "example.ts.net".into(),
                name: String::new(),
                addresses: vec!["100.64.0.7".into()],
                key_expiry: Some("2027-06-01T00:00:00Z".into()),
                error: String::new(),
            }
        );
    }
}
