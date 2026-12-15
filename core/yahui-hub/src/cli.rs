//! `yahui-gateway hub …`: run the hub and manage its devices.

use crate::discovery::{
    default_hc_socket, default_herdr_endpoints, local_herdr_name, BridgeTemplate, HcProvider,
    HerdrEndpointsProvider, LocalProvider, Provider, StaticFileProvider,
};
use crate::hub::{Hub, HubConfig};
use crate::link::LinkConfig;
use crate::store::HubStore;
use clap::{Args, Subcommand, ValueEnum};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;
use tracing::level_filters::LevelFilter;
use yahui_protocol::jsonrpc::Permission;

#[derive(Subcommand, Debug)]
#[allow(clippy::large_enum_variant)] // parsed once
pub enum HubCmd {
    /// Run the hub in the foreground.
    Run(RunArgs),
    /// Manage authorized devices.
    Device {
        #[command(subcommand)]
        cmd: DeviceCmd,
    },
    /// Print the hub's identity: gateway_id and certificate fingerprint.
    Info {
        #[arg(long)]
        state_dir: Option<PathBuf>,
    },
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum PermissionArg {
    Read,
    Control,
}

#[derive(Subcommand, Debug)]
pub enum DeviceCmd {
    /// Register a device by its public key (tests and tools that hold a key
    /// pair already). Prints what that client needs besides its own private
    /// key: gateway id, certificate fingerprint, device id. Phones, tablets
    /// and `yahui pair` pair with a one-time code instead (`yahui-gateway pair`).
    Add {
        #[arg(long)]
        state_dir: Option<PathBuf>,
        #[arg(long)]
        name: String,
        #[arg(long, value_enum)]
        permission: PermissionArg,
        /// The device's public key: DER SubjectPublicKeyInfo, base64.
        #[arg(long, required_unless_present = "generate_key")]
        public_key: Option<String>,
        /// Test harnesses on one computer: make the key pair here and print
        /// the whole credential (with the private key) for a command-line
        /// client's `--hubs` file. The hub's state still gets only the
        /// public key. Never for a phone: phones pair with a code.
        #[arg(long, conflicts_with = "public_key")]
        generate_key: bool,
        /// Address(es) to print with it.
        #[arg(long = "address")]
        addresses: Vec<String>,
    },
    /// List devices as JSON (public keys only; nothing secret is stored).
    List {
        #[arg(long)]
        state_dir: Option<PathBuf>,
    },
    /// Revoke a device: its key stops working and its live connections
    /// are closed by the running hub.
    Revoke {
        #[arg(long)]
        state_dir: Option<PathBuf>,
        id: String,
    },
}

#[derive(Args, Debug)]
pub struct RunArgs {
    /// Private state (identity, certificate, devices). Default: $XDG_STATE_HOME/yahui/hub.
    #[arg(long)]
    state_dir: Option<PathBuf>,
    /// TLS listen address for paired devices. Default: 127.0.0.1:7443,
    /// unless `--listen-unix` is given (then no TCP port is opened).
    #[arg(long)]
    listen: Option<SocketAddr>,
    /// The owner's local socket: no TLS and no pairing; a process of this
    /// OS user that connects is the owner with control permission. Its
    /// directory is made 0700 (an existing one must be), the socket 0600.
    #[arg(long)]
    listen_unix: Option<PathBuf>,
    /// Stop when stdin reaches end of file: the app that started the hub
    /// holds the other end, so the hub ends with it (even if it crashes).
    #[arg(long)]
    exit_on_stdin_eof: bool,
    /// A further address offered to devices (repeatable), besides the listen address.
    #[arg(long = "advertise")]
    advertise: Vec<String>,
    /// Offer devices only the `--advertise` addresses, in the order given,
    /// not the listen address: for a hub that devices reach only through
    /// those (a port forward, a proxy, a container).
    #[arg(long, requires = "advertise")]
    advertise_only: bool,
    /// Bridge argv (JSON array) to this machine's own source. Default:
    /// this executable with `bridge`.
    #[arg(long)]
    local_bridge: Option<String>,
    /// Label of this machine. Default: the host name.
    #[arg(long)]
    local_label: Option<String>,
    /// Do not list this machine.
    #[arg(long)]
    no_local: bool,
    /// Static machine list: `{"machines":[{"label","bridge_command":[...]}]}`.
    #[arg(long)]
    machines_config: Option<PathBuf>,
    /// Herdr's endpoint catalog: a path, `auto` (Herdr's default) or `off`.
    #[arg(long, default_value = "auto")]
    herdr_endpoints: String,
    /// herdr-core's socket for `machine.list`: a path, `auto` or `off`.
    #[arg(long, default_value = "auto")]
    hc_socket: String,
    /// SSH bridge argv template (JSON array) with `{target}`/`{session}`.
    #[arg(long)]
    ssh_template: Option<String>,
    /// Shell line run on the destination by herdr-core `via` commands.
    #[arg(long, default_value = "yahui-gateway bridge")]
    remote_line: String,
    /// How often providers are re-read.
    #[arg(long, default_value_t = 2000)]
    poll_interval_ms: u64,
    #[arg(long, default_value_t = 200)]
    backoff_base_ms: u64,
    #[arg(long, default_value_t = 30_000)]
    backoff_max_ms: u64,
    #[arg(long, default_value_t = 15_000)]
    hello_timeout_ms: u64,
    /// Bound of each client's outbound queue; a client that does not read is disconnected.
    #[arg(long, default_value_t = 16 * 1024 * 1024)]
    client_queue_bytes: usize,
    /// Per terminal view and terminal: queued `append` notification bytes
    /// before the view is closed with `event_overflow`.
    #[arg(long, default_value_t = 2 * 1024 * 1024)]
    term_stream_bytes: usize,
    /// Per terminal view: queued output notification bytes.
    #[arg(long, default_value_t = 16 * 1024 * 1024)]
    term_frame_bytes: usize,
    /// Per terminal view: queued ordered notifications (effects, membership, state).
    #[arg(long, default_value_t = 256)]
    term_ordered: usize,
    /// error | warn | info | debug | trace. Default: $YAHUI_LOG, else info.
    #[arg(long)]
    log_level: Option<String>,
}

fn default_state_dir() -> Result<PathBuf, String> {
    if let Some(d) = std::env::var_os("XDG_STATE_HOME").filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(d).join("yahui/hub"));
    }
    let home = std::env::var_os("HOME").ok_or("HOME is not set; pass --state-dir")?;
    Ok(PathBuf::from(home).join(".local/state/yahui/hub"))
}

fn state_dir(d: Option<PathBuf>) -> Result<PathBuf, String> {
    match d {
        Some(p) => Ok(p),
        None => default_state_dir(),
    }
}

pub fn init_logging(level: Option<&str>) {
    let text = level
        .map(str::to_owned)
        .or_else(|| std::env::var("YAHUI_LOG").ok())
        .unwrap_or_else(|| "info".into());
    let filter = text.parse::<LevelFilter>().unwrap_or(LevelFilter::INFO);
    let _ = tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .with_max_level(filter)
        .try_init();
}

/// The local machine's default label: `$HOSTNAME` when exported, else the
/// system's host name (`gethostname`, on Linux and macOS alike; macOS has no
/// `/proc` and its shells do not export `HOSTNAME`).
fn hostname() -> String {
    std::env::var("HOSTNAME")
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .or_else(system_hostname)
        .unwrap_or_else(|| "local".into())
}

fn system_hostname() -> Option<String> {
    let mut buf = [0u8; 256];
    // SAFETY: buf is writable for its length.
    if unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) } != 0 {
        return None;
    }
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    let s = String::from_utf8_lossy(&buf[..end]).trim().to_owned();
    (!s.is_empty()).then_some(s)
}

fn argv(json: &str, what: &str) -> Result<Vec<String>, String> {
    let v: Vec<String> = serde_json::from_str(json)
        .map_err(|e| format!("{what}: not a JSON array of strings: {e}"))?;
    if v.is_empty() {
        return Err(format!("{what}: empty"));
    }
    Ok(v)
}

fn fail(msg: impl std::fmt::Display) -> ExitCode {
    eprintln!("yahui-gateway hub: {msg}");
    ExitCode::FAILURE
}

/// Entry point of `yahui-gateway hub …`.
pub fn main(cmd: HubCmd) -> ExitCode {
    match cmd {
        HubCmd::Run(a) => {
            init_logging(a.log_level.as_deref());
            let lifeline = a.exit_on_stdin_eof;
            match build_config(a) {
                Ok(cfg) => run(cfg, lifeline),
                Err(e) => fail(e),
            }
        }
        HubCmd::Info { state_dir: d } => {
            let r = state_dir(d).and_then(|d| HubStore::open(&d).map_err(|e| e.to_string()));
            match r {
                Ok(s) => {
                    println!(
                        "{}",
                        serde_json::json!({"gateway_id": s.gateway_id(), "cert_sha256": s.cert_sha256()})
                    );
                    ExitCode::SUCCESS
                }
                Err(e) => fail(e),
            }
        }
        HubCmd::Device { cmd } => device(cmd),
    }
}

fn device(cmd: DeviceCmd) -> ExitCode {
    let r = (|| -> Result<serde_json::Value, String> {
        match cmd {
            DeviceCmd::Add {
                state_dir: d,
                name,
                permission,
                public_key,
                generate_key,
                addresses,
            } => {
                use base64::Engine;
                let b64 = base64::engine::general_purpose::STANDARD;
                let s = HubStore::open(&state_dir(d)?).map_err(|e| e.to_string())?;
                let perm = match permission {
                    PermissionArg::Read => Permission::Read,
                    PermissionArg::Control => Permission::Control,
                };
                let (spki, private) = if generate_key {
                    let kp = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256)
                        .map_err(|e| e.to_string())?;
                    (kp.public_key_der(), Some(b64.encode(kp.serialize_der())))
                } else {
                    let k = public_key.unwrap_or_default();
                    let spki = b64
                        .decode(k.trim())
                        .map_err(|e| format!("--public-key: not base64: {e}"))?;
                    (spki, None)
                };
                let dev = s
                    .add_device(&name, "cli", perm, &spki)
                    .map_err(|e| e.to_string())?;
                let mut v = serde_json::json!({"gateway_id": s.gateway_id(),
                    "cert_sha256": s.cert_sha256(), "addresses": addresses,
                    "device_id": dev.id, "permission": dev.permission});
                if let Some(k) = private {
                    v["device_key"] = serde_json::json!(k);
                }
                Ok(v)
            }
            DeviceCmd::List { state_dir: d } => {
                let s = HubStore::open(&state_dir(d)?).map_err(|e| e.to_string())?;
                let f = s.load_devices().map_err(|e| e.to_string())?;
                Ok(serde_json::json!(f
                    .devices
                    .iter()
                    .map(|d| serde_json::json!({"id": d.id, "name": d.name,
                        "kind": d.kind, "permission": d.permission,
                        "revoked": d.is_revoked(), "key_sha256": d.key_sha256,
                        "created_at_unix": d.created_at_unix}))
                    .collect::<Vec<_>>()))
            }
            DeviceCmd::Revoke { state_dir: d, id } => {
                let s = HubStore::open(&state_dir(d)?).map_err(|e| e.to_string())?;
                let dev = s.revoke_device(&id).map_err(|e| e.to_string())?;
                Ok(serde_json::json!({"id": dev.id, "revoked": true}))
            }
        }
    })();
    match r {
        Ok(v) => {
            println!("{v}");
            ExitCode::SUCCESS
        }
        Err(e) => fail(e),
    }
}

fn build_config(a: RunArgs) -> Result<HubConfig, String> {
    let dir = state_dir(a.state_dir)?;
    let default_tcp: SocketAddr = "127.0.0.1:7443".parse().expect("valid address");
    let mut cfg = HubConfig::new(dir, a.listen.unwrap_or(default_tcp));
    cfg.listen = match (a.listen, &a.listen_unix) {
        (Some(l), _) => Some(l),
        (None, Some(_)) => None,
        (None, None) => Some(default_tcp),
    };
    cfg.listen_unix = a.listen_unix.clone();
    cfg.advertise = a.advertise;
    cfg.advertise_only = a.advertise_only;
    cfg.hub_name = a.local_label.clone().unwrap_or_else(hostname);
    cfg.poll_interval = Duration::from_millis(a.poll_interval_ms.max(50));
    cfg.client_queue_bytes = a.client_queue_bytes;
    cfg.terminal = crate::terminal::TermLimits {
        max_stream_bytes: a.term_stream_bytes.max(1),
        max_frame_bytes: a.term_frame_bytes.max(1),
        max_ordered: a.term_ordered.max(1),
        ..crate::terminal::TermLimits::default()
    };
    cfg.link = LinkConfig {
        backoff_base: Duration::from_millis(a.backoff_base_ms.max(1)),
        backoff_max: Duration::from_millis(a.backoff_max_ms.max(1)),
        hello_timeout: Duration::from_millis(a.hello_timeout_ms.max(1)),
        ..LinkConfig::default()
    };
    let mut template = BridgeTemplate {
        remote_line: a.remote_line,
        ..BridgeTemplate::default()
    };
    if let Some(t) = &a.ssh_template {
        template.ssh_template = argv(t, "--ssh-template")?;
    }
    let mut providers: Vec<Arc<dyn Provider>> = Vec::new();
    if !a.no_local {
        let bridge = match &a.local_bridge {
            Some(j) => argv(j, "--local-bridge")?,
            None => {
                let exe = std::env::current_exe().map_err(|e| e.to_string())?;
                vec![exe.to_string_lossy().into_owned(), "bridge".into()]
            }
        };
        providers.push(Arc::new(LocalProvider {
            label: a.local_label.unwrap_or_else(hostname),
            herdr_name: Some(local_herdr_name()),
            bridge,
        }));
    }
    let herdr = match a.herdr_endpoints.as_str() {
        "off" => None,
        "auto" => default_herdr_endpoints(),
        p => Some(PathBuf::from(p)),
    };
    if let Some(p) = a.machines_config {
        providers.push(Arc::new(StaticFileProvider::new(p, herdr.clone())));
    }
    if let Some(path) = herdr {
        providers.push(Arc::new(HerdrEndpointsProvider {
            path,
            template: template.clone(),
        }));
    }
    let hc = match a.hc_socket.as_str() {
        "off" => None,
        "auto" => default_hc_socket(),
        p => Some(PathBuf::from(p)),
    };
    if let Some(socket) = hc {
        providers.push(Arc::new(HcProvider {
            socket,
            template,
            timeout: Duration::from_secs(3),
        }));
    }
    cfg.providers = providers;
    Ok(cfg)
}

/// Runs a hub until SIGTERM/SIGINT, or until stdin ends when `lifeline`.
pub fn run(cfg: HubConfig, lifeline: bool) -> ExitCode {
    run_with(cfg, lifeline, |_| {})
}

/// [`run`], handing the hub to `started` before it serves: what the
/// embedding process needs of it, it asks in-process.
pub fn run_with(cfg: HubConfig, lifeline: bool, started: impl FnOnce(&Arc<Hub>)) -> ExitCode {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    rt.block_on(async move {
        let hub = match Hub::new(cfg) {
            Ok(h) => h,
            Err(e) => return fail(e),
        };
        started(&hub);
        let h2 = hub.clone();
        tokio::spawn(async move {
            use tokio::signal::unix::{signal, SignalKind};
            let mut term = signal(SignalKind::terminate()).expect("signal handler");
            let mut int = signal(SignalKind::interrupt()).expect("signal handler");
            tokio::select! {
                _ = term.recv() => {}
                _ = int.recv() => {}
            }
            tracing::info!("signal received; shutting down");
            h2.shutdown();
        });
        if lifeline {
            let h3 = hub.clone();
            // A plain thread: a blocking read on tokio's stdin would keep
            // the runtime from shutting down.
            std::thread::spawn(move || {
                use std::io::Read;
                let mut stdin = std::io::stdin();
                let mut buf = [0u8; 256];
                loop {
                    match stdin.read(&mut buf) {
                        Ok(0) => break,
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                        Err(_) => break,
                        Ok(_) => {}
                    }
                }
                tracing::info!(
                    "stdin closed (the app that started the hub is gone); shutting down"
                );
                h3.shutdown();
            });
        }
        match hub.run().await {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => fail(e),
        }
    })
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    #[derive(Parser)]
    struct Run {
        #[command(flatten)]
        args: super::RunArgs,
    }

    fn parse(extra: &[&str]) -> Result<super::RunArgs, clap::Error> {
        let base = [
            "run",
            "--state-dir",
            "/Users/example/state",
            "--no-local",
            "--herdr-endpoints",
            "off",
            "--hc-socket",
            "off",
        ];
        Run::try_parse_from(base.iter().chain(extra)).map(|r| r.args)
    }

    #[test]
    fn advertise_only_needs_an_advertised_address() {
        let e = parse(&["--advertise-only"]).expect_err("refused");
        assert_eq!(e.kind(), clap::error::ErrorKind::MissingRequiredArgument);
        assert!(e.to_string().contains("--advertise"), "{e}");

        let a = parse(&[
            "--advertise",
            "machine-a.example.ts.net:7443",
            "--advertise-only",
        ])
        .unwrap();
        let cfg = super::build_config(a).unwrap();
        assert!(cfg.advertise_only);
        assert_eq!(cfg.advertise, ["machine-a.example.ts.net:7443"]);

        let cfg = super::build_config(parse(&[]).unwrap()).unwrap();
        assert!(!cfg.advertise_only && cfg.advertise.is_empty());
    }

    #[test]
    fn system_hostname_is_the_hosts_name() {
        let name = super::system_hostname().expect("gethostname");
        let out = std::process::Command::new("hostname")
            .output()
            .expect("run hostname");
        assert_eq!(name, String::from_utf8_lossy(&out.stdout).trim());
    }
}
