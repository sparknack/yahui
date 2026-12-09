//! `yahui forward`: a port forward to a machine's loopback port
//! (docs/01-overview/01.06-forwarding.md).
//!
//! ```text
//! yahui forward <machine> <remote_port> [--local N] [--for SECS]
//! ```
//!
//! Opens the forward (probing the machine's port first), prints
//! `{"type":"forward","id","local_port","local_url","remote_port","machine"}`
//! and then one JSON line per change of the forward (state, connection
//! and byte counts at most twice a second) until Ctrl-C or SIGTERM (or
//! `--for` seconds). Errors print the code
//! (`yahui: connection_refused: …`) and exit 1. A forward lives as long as
//! the client holding it, so there is no `forward list` here: the process
//! is the forward (the app lists its own).

use crate::print;
use serde_json::json;
use std::process::ExitCode;
use std::time::Duration;
use yahui_client::{Client, ForwardEvent, ForwardState};
use yahui_protocol::MachineId;

pub async fn run(
    client: &Client,
    m: &MachineId,
    remote_port: u16,
    local: Option<u16>,
    timeout: Option<Duration>,
) -> Result<ExitCode, String> {
    let mut events = client.subscribe_forwards();
    let f = client
        .forward_open(m, remote_port, local)
        .await
        .map_err(|e| e.to_string())?;
    print(&json!({
        "type": "forward", "id": f.id, "machine": f.machine, "remote_port": f.remote_port,
        "local_port": f.local_port, "local_url": f.local_url,
    }));
    let stop = async {
        match timeout {
            Some(t) => tokio::time::sleep(t).await,
            None => std::future::pending().await,
        }
    };
    tokio::pin!(stop);
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        .map_err(|e| e.to_string())?;
    loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => break,
            _ = term.recv() => break,
            _ = &mut stop => break,
            e = events.recv() => match e {
                Ok(ForwardEvent::Changed(i)) if i.id == f.id => {
                    let mut v = serde_json::to_value(&i).unwrap_or_default();
                    v["type"] = json!("changed");
                    print(&v);
                    if i.state == ForwardState::Stopped {
                        return Ok(ExitCode::FAILURE);
                    }
                }
                Ok(_) => {}
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(_) => break,
            },
        }
    }
    client.forward_stop(&f.id);
    Ok(ExitCode::SUCCESS)
}
