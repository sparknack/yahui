//! Connections to this machine's own loopback ports (`forward.*`,
//! docs/01-overview/01.06-forwarding.md).
//!
//! The only target is the loopback interface: `127.0.0.1`, then `::1` (a
//! dev server may listen on either). No request names a host, so nothing
//! here can reach another computer. The stream itself is a
//! [`yahui_protocol::forward::pump::Pump`] wired into the connection by
//! [`crate::server`].

use serde_json::json;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;
use tokio::net::TcpStream;
use yahui_protocol::{ApiError, ApiErrorCode, Retry};

/// The loopback addresses tried for `port`, in order.
pub fn targets(port: u16) -> [SocketAddr; 2] {
    [
        SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
        SocketAddr::from((Ipv6Addr::LOCALHOST, port)),
    ]
}

fn details(port: u16, reason: Option<&str>) -> serde_json::Map<String, serde_json::Value> {
    let mut d = serde_json::Map::new();
    d.insert("port".into(), json!(port));
    if let Some(r) = reason {
        d.insert("reason".into(), json!(r));
    }
    d
}

/// Connects to `port` on the loopback interface within `timeout`.
/// `connection_refused` when neither address accepts (nothing listens);
/// `connect_failed` (`details.reason`: `timeout` or the OS error) otherwise.
pub async fn connect_loopback(
    port: u16,
    timeout: Duration,
) -> Result<(TcpStream, SocketAddr), ApiError> {
    if port == 0 {
        return Err(ApiError::new(
            ApiErrorCode::Unknown("invalid_params".into()),
            "port must be 1..=65535",
            Retry::Never,
        ));
    }
    let deadline = tokio::time::Instant::now() + timeout;
    let mut other: Option<String> = None;
    for addr in targets(port) {
        match tokio::time::timeout_at(deadline, TcpStream::connect(addr)).await {
            Ok(Ok(s)) => {
                let _ = s.set_nodelay(true);
                return Ok((s, addr));
            }
            Ok(Err(e)) if e.kind() == std::io::ErrorKind::ConnectionRefused => {}
            // No IPv6 on this machine: the same as nothing listening there.
            Ok(Err(e))
                if matches!(
                    e.raw_os_error(),
                    Some(libc::EADDRNOTAVAIL | libc::EAFNOSUPPORT | libc::ENETUNREACH)
                ) => {}
            Ok(Err(e)) => other = Some(e.to_string()),
            Err(_) => {
                return Err(ApiError::new(
                    ApiErrorCode::ConnectFailed,
                    format!("connecting to port {port} timed out"),
                    Retry::Safe,
                )
                .with_details(details(port, Some("timeout"))))
            }
        }
    }
    Err(match other {
        Some(e) => ApiError::new(
            ApiErrorCode::ConnectFailed,
            format!("cannot connect to port {port}: {e}"),
            Retry::Safe,
        )
        .with_details(details(port, Some(&e))),
        None => ApiError::new(
            ApiErrorCode::ConnectionRefused,
            format!("nothing is listening on port {port}"),
            Retry::Safe,
        )
        .with_details(details(port, None)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn refused_and_accepted_ports() {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        let (_, addr) = connect_loopback(port, Duration::from_secs(2))
            .await
            .unwrap();
        assert_eq!(addr.ip(), std::net::IpAddr::from(Ipv4Addr::LOCALHOST));
        drop(l);
        let e = connect_loopback(port, Duration::from_secs(2))
            .await
            .unwrap_err();
        assert_eq!(e.code, ApiErrorCode::ConnectionRefused);
        assert_eq!(e.details.unwrap()["port"], json!(port));
    }
}
