//! `yahui-gateway relay serve` (the self-hosted relay, docs/02-gateway/
//! 02.08-relay.md "Self-hosted relay") and `relay health` (the container's
//! health check). The server itself is `yahui_relay::serve`.

use clap::Args;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;
use yahui_relay::serve;

/// Options of `relay serve`; each also reads a `YAHUI_RELAY_*` variable.
#[derive(Args, Debug)]
pub struct ServeArgs {
    /// Address to listen on. Plain HTTP unless --tls-cert is given: keep the
    /// default (loopback) behind a TLS reverse proxy.
    #[arg(long, env = "YAHUI_RELAY_LISTEN", default_value = serve::DEFAULT_LISTEN)]
    listen: SocketAddr,
    /// The users file (0600): one user per line, `on|off DATE HASH[,HASH]
    /// LABEL` (`relay users` edits it); a plain list of SHA-256 hashes is
    /// one user. Re-read when it changes and on SIGHUP (sockets of
    /// credentials no longer accepted are closed); the relay does not start
    /// without an enabled user.
    #[arg(long, env = "YAHUI_RELAY_CREDENTIALS_FILE")]
    credentials_file: PathBuf,
    /// Serve HTTPS with this certificate chain (PEM); reloaded when it
    /// changes and on SIGHUP. The certificate must be publicly trusted.
    #[arg(long, env = "YAHUI_RELAY_TLS_CERT", requires = "tls_key")]
    tls_cert: Option<PathBuf>,
    /// The private key of --tls-cert (PEM).
    #[arg(long, env = "YAHUI_RELAY_TLS_KEY", requires = "tls_cert")]
    tls_key: Option<PathBuf>,
    /// Take client addresses from X-Forwarded-For (its last entry). Only
    /// behind a reverse proxy that sets it (Caddy does).
    #[arg(long, env = "YAHUI_RELAY_TRUST_PROXY")]
    trust_proxy: bool,
    /// Open connections, all kinds.
    #[arg(long, env = "YAHUI_RELAY_MAX_CONNECTIONS", default_value_t = serve::MAX_CONNECTIONS)]
    max_connections: usize,
    /// Connections still in their handshake from one address (without
    /// --trust-proxy; behind a proxy that is the proxy's job).
    #[arg(long, env = "YAHUI_RELAY_MAX_HANDSHAKES_PER_IP", default_value_t = serve::MAX_HANDSHAKES_PER_IP)]
    max_handshakes_per_ip: usize,
    /// Hubs listening (the Mac and each machine: one each).
    #[arg(long, env = "YAHUI_RELAY_MAX_LISTENERS", default_value_t = serve::MAX_LISTENERS)]
    max_listeners: usize,
    /// Device sessions at once.
    #[arg(long, env = "YAHUI_RELAY_MAX_SESSIONS", default_value_t = serve::MAX_SESSIONS)]
    max_sessions: usize,
    /// Device sessions at once to one hub.
    #[arg(long, env = "YAHUI_RELAY_MAX_SESSIONS_PER_LISTENER", default_value_t = serve::MAX_SESSIONS_PER_LISTENER)]
    max_sessions_per_listener: usize,
    /// Bytes queued towards one socket before its peer is held back.
    #[arg(long, env = "YAHUI_RELAY_BUFFER_BYTES", default_value_t = serve::BUFFER_BYTES)]
    buffer_bytes: usize,
    /// Largest WebSocket message (clients send at most 64 KiB).
    #[arg(long, env = "YAHUI_RELAY_MAX_MESSAGE_BYTES", default_value_t = serve::MAX_MESSAGE)]
    max_message_bytes: usize,
    /// A socket with no traffic either way for this long is closed.
    #[arg(long, env = "YAHUI_RELAY_IDLE_TIMEOUT_SECS", default_value_t = serve::IDLE_TIMEOUT.as_secs())]
    idle_timeout_secs: u64,
    /// TLS handshake and request head must arrive within this.
    #[arg(long, env = "YAHUI_RELAY_HANDSHAKE_TIMEOUT_SECS", default_value_t = serve::HANDSHAKE_TIMEOUT.as_secs())]
    handshake_timeout_secs: u64,
    /// A device session the hub has not accepted within this is closed.
    #[arg(long, env = "YAHUI_RELAY_ACCEPT_TIMEOUT_SECS", default_value_t = serve::ACCEPT_TIMEOUT.as_secs())]
    accept_timeout_secs: u64,
    /// Refused credentials per client address and minute before 429.
    #[arg(long, env = "YAHUI_RELAY_AUTH_FAILURES_PER_MINUTE", default_value_t = serve::AUTH_FAILURES_PER_MINUTE)]
    auth_failures_per_minute: u32,
    /// Pairing dials (devices pairing through the relay, no credential)
    /// per client address and minute before 429; every one counts.
    #[arg(long, env = "YAHUI_RELAY_PAIRING_DIALS_PER_MINUTE", default_value_t = yahui_relay::pairing::DIALS_PER_MINUTE)]
    pairing_dials_per_minute: u32,
    /// Pairing listeners one user may have open at once.
    #[arg(long, env = "YAHUI_RELAY_MAX_PAIRING_LISTENERS_PER_USER", default_value_t = yahui_relay::pairing::MAX_LISTENERS_PER_USER)]
    max_pairing_listeners_per_user: usize,
    /// Plain text (one line, at most 300 characters) returned to a client
    /// whose credential is not accepted, e.g. where to ask for access; the
    /// Mac shows it in its relay check. Not secret: anyone can read it.
    #[arg(long, env = "YAHUI_RELAY_REFUSAL_MESSAGE")]
    refusal_message: Option<String>,
    /// error | warn | info | debug | trace. Default: $YAHUI_LOG, else info.
    #[arg(long, env = "YAHUI_RELAY_LOG")]
    log_level: Option<String>,
    /// How often the credentials file and the certificate are looked at.
    #[arg(long, hide = true, default_value_t = 2000)]
    reload_interval_ms: u64,
    /// Tests (debug builds): record what is forwarded into this file.
    #[arg(long, hide = true)]
    test_record: Option<PathBuf>,
}

pub fn run(a: ServeArgs) -> ExitCode {
    crate::init_logging(a.log_level.as_deref());
    let limits = serve::Limits {
        max_connections: a.max_connections,
        max_handshakes_per_ip: a.max_handshakes_per_ip,
        max_listeners: a.max_listeners,
        max_sessions: a.max_sessions,
        max_sessions_per_listener: a.max_sessions_per_listener,
        buffer_bytes: a.buffer_bytes,
        max_message: a.max_message_bytes,
        idle_timeout: Duration::from_secs(a.idle_timeout_secs.max(1)),
        handshake_timeout: Duration::from_secs(a.handshake_timeout_secs.max(1)),
        accept_timeout: Duration::from_secs(a.accept_timeout_secs.max(1)),
        auth_failures_per_minute: a.auth_failures_per_minute,
        pairing_dials_per_minute: a.pairing_dials_per_minute,
        max_pairing_listeners_per_user: a.max_pairing_listeners_per_user.max(1),
    };
    let observer: Option<std::sync::Arc<dyn serve::Observer>> = match &a.test_record {
        None => None,
        #[cfg(debug_assertions)]
        Some(p) => match serve::FileRecorder::create(p) {
            Ok(r) => Some(std::sync::Arc::new(r)),
            Err(e) => {
                eprintln!("yahui-gateway relay serve: {}: {e}", p.display());
                return ExitCode::from(2);
            }
        },
        #[cfg(not(debug_assertions))]
        Some(_) => {
            eprintln!("yahui-gateway relay serve: --test-record is for debug builds");
            return ExitCode::from(2);
        }
    };
    let opts = serve::RunOptions {
        listen: a.listen,
        credentials_file: a.credentials_file,
        tls_cert: a.tls_cert,
        tls_key: a.tls_key,
        trust_proxy: a.trust_proxy,
        limits,
        version: crate::VERSION.to_owned(),
        reload_interval: Duration::from_millis(a.reload_interval_ms.max(50)),
        observer,
        refusal_message: a.refusal_message,
    };
    let rt = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(r) => r,
        Err(e) => {
            eprintln!("yahui-gateway relay serve: {e}");
            return ExitCode::from(2);
        }
    };
    match rt.block_on(serve::run(opts)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            tracing::error!(error = %e, "relay not started");
            eprintln!("yahui-gateway relay serve: {e}");
            ExitCode::from(2)
        }
    }
}

/// `relay health`: exit 0 when a relay on this host answers `/healthz`.
pub fn health(addr: &str) -> ExitCode {
    let ok = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map(|rt| rt.block_on(serve::health(addr)))
        .unwrap_or(false);
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
