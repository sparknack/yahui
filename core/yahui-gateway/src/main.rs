//! `yahui-gateway`: the Yahui gateway binary.
//!
//! - `yahui-gateway source [opts]` runs the per-machine source daemon in the
//!   foreground.
//! - `yahui-gateway bridge [opts]` connects stdin/stdout to the daemon's
//!   local socket and copies bytes both ways without parsing anything. If no
//!   daemon is running it starts one detached (same binary, `source`
//!   subcommand, same options) and waits for its socket.
//!
//! `--backend` is repeatable (or comma-separated): `--backend herdr
//! --backend herdr-core` serves both runtimes of the machine from one source
//! (`yahui_source::composite`). The bridge passes the same selection to a
//! daemon it starts.
//!
//! - `yahui-gateway app-hub --home DIR` is the Mac app's own hub (on the
//!   owner's local socket) and `yahui-gateway machines …` manages its
//!   machines ([`machines`]); `remote-bridge` reaches a machine added over
//!   ssh and keeps its gateway at this build's version ([`remote`]);
//!   `herdr-status` says whether this user's Herdr runs; `stop` stops the
//!   source daemon of one state directory ([`daemonctl`]).
//! - `yahui-gateway testrun hub|ctl|watch` is Test Run, the app's
//!   developer window: a hub of its own and a fake source that plays
//!   recorded agent conversations ([`testrun`]).
//!
//! Logs go to stderr only: in bridge mode stdout is the protocol stream.

mod bridge;
mod daemonctl;
mod herdr_profiles;

/// Unit tests that spawn a child hold this, and so do those whose result
/// depends on a socket being closed: on macOS a socket's close-on-exec
/// flag is set after socket() (not atomically), so a child spawned by a
/// concurrent test in between inherits the descriptor and keeps the
/// socket open (herdr_status's "stale socket" step answered as running
/// under a full `cargo test --workspace` on macOS).
#[cfg(test)]
pub(crate) static SPAWN_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
mod herdr_status;
mod hubctl;
mod localsrc;
mod machinehub;
mod machines;
mod relayctl;
mod relayserve;
mod relayusers;
mod remote;
mod replicate;
mod testrun;

/// The product version of this build (`YAHUI_VERSION` at build time).
pub const VERSION: &str = concat!(
    env!("YAHUI_BUILD_VERSION"),
    " (",
    env!("YAHUI_BUILD_COMMIT"),
    ")"
);

/// The version this process reports to the app (`hub.status`, `hub-ctl`)
/// and, as a source, to its hub (`session.hello`). Debug builds honour
/// `YAHUI_GATEWAY_TEST_VERSION`, so tests can run a hub or a source that
/// looks like another version; release builds never do.
pub fn version() -> String {
    #[cfg(debug_assertions)]
    if let Some(v) = std::env::var("YAHUI_GATEWAY_TEST_VERSION")
        .ok()
        .filter(|v| !v.is_empty())
    {
        return v;
    }
    VERSION.to_owned()
}

/// The device id the owner's local connection reports (yahui-hub `local`).
pub const OWNER_DEVICE: &str = yahui_hub::local::OWNER_DEVICE_ID;

use clap::{Args, Parser, Subcommand, ValueEnum};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;
use tracing::level_filters::LevelFilter;
use yahui_protocol::catalog::Backend as BackendKind;
use yahui_source::backend::Backend;
use yahui_source::composite::CompositeBackend;
use yahui_source::daemon::{BackendChoice, DaemonConfig, DaemonError, ProvidedBackend};
use yahui_source::engine::EngineConfig;
use yahui_source::server::SourceConfig;

#[derive(Parser)]
#[command(
    name = "yahui-gateway",
    version = VERSION,
    about = "Yahui gateway: source daemon and SSH bridge"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Run the source daemon in the foreground.
    Source(DaemonArgs),
    /// Copy stdio to the source's socket, starting the daemon if needed.
    Bridge {
        #[command(flatten)]
        daemon: DaemonArgs,
        /// How long to wait for a daemon this bridge started.
        #[arg(long, default_value_t = 10_000)]
        start_timeout_ms: u64,
    },
    /// This Mac's bridge to the user's one source in `DIR` (`~/.yahui`):
    /// the gateway there is installed or updated by the never-downgrade
    /// rule first, then its `bridge ARGS` runs (the app's This Mac).
    #[command(hide = true)]
    LocalBridge {
        #[arg(long)]
        dir: PathBuf,
        #[arg(last = true)]
        args: Vec<String>,
    },
    /// Run the hub, or manage its devices.
    Hub {
        #[command(subcommand)]
        cmd: yahui_hub::cli::HubCmd,
    },
    /// Stop the source daemon of one state directory (only that process).
    Stop {
        #[arg(long)]
        state_dir: PathBuf,
        #[arg(long, default_value_t = 10_000)]
        timeout_ms: u64,
    },
    /// Whether this OS user's Herdr (default session) runs; one JSON object.
    HerdrStatus,
    /// What this gateway is (version, build number, the managers it
    /// accepts); one JSON line. A managing Mac reads it over ssh.
    BuildInfo,
    /// The Mac app's hub in the foreground: the owner's local socket, the
    /// machines of `--home`, devices when the owner allows them. `hub-ctl
    /// start` runs it detached; the login LaunchAgent runs it directly.
    AppHub {
        #[arg(long)]
        home: Option<PathBuf>,
        #[arg(long)]
        log_level: Option<String>,
    },
    /// A machine's own hub for direct device access (run over ssh by the Mac).
    MachineHub {
        #[command(subcommand)]
        cmd: MachineHubCmd,
    },
    /// Start, stop or inspect the app's hub (JSON lines on stdout).
    HubCtl {
        #[arg(long, global = true)]
        home: Option<PathBuf>,
        #[command(subcommand)]
        cmd: HubCtlCmd,
    },
    /// Pair a device: prints the pairing payload, then how it ended.
    /// Closing stdin withdraws the code.
    Pair {
        #[arg(long)]
        home: Option<PathBuf>,
        #[arg(long, value_parser = ["control", "read"])]
        permission: String,
        /// How long the code works (default: the hub's, 5 minutes).
        #[arg(long)]
        ttl_secs: Option<u64>,
    },
    /// The devices paired with the app's hub.
    Devices {
        #[arg(long, global = true)]
        home: Option<PathBuf>,
        #[command(subcommand)]
        cmd: DevicesCmd,
    },
    /// "Start at login": a per-user LaunchAgent that runs `app-hub`.
    LoginItem {
        #[arg(long, global = true)]
        home: Option<PathBuf>,
        /// Where the LaunchAgent goes (default ~/Library/LaunchAgents).
        #[arg(long, global = true)]
        launch_agents_dir: Option<PathBuf>,
        #[arg(value_parser = ["enable", "disable", "status"])]
        action: String,
    },
    /// The bridge to a machine added over ssh: updates its gateway when it
    /// is another version, then runs `ssh TARGET … bridge`.
    RemoteBridge {
        #[arg(long)]
        target: String,
        #[arg(long, default_value = remote::DEFAULT_INSTALL_DIR)]
        install_dir: String,
        /// Gateways for other machines (default: beside this executable).
        #[arg(long)]
        payload_dir: Option<PathBuf>,
    },
    /// The Mac app's machines (JSON lines on stdout).
    Machines {
        #[arg(long, global = true)]
        home: Option<PathBuf>,
        #[command(subcommand)]
        cmd: MachinesCmd,
    },
    /// The relay (step 3): set up, show, rotate the credential, remove, check.
    Relay {
        #[arg(long, global = true)]
        home: Option<PathBuf>,
        #[command(subcommand)]
        cmd: RelayCmd,
    },
    /// Test Run: recorded agent conversations played into a fake terminal,
    /// rendered by a hub of its own (JSON lines on stdout).
    Testrun {
        #[command(subcommand)]
        cmd: TestrunCmd,
    },
}

#[derive(Subcommand)]
enum TestrunCmd {
    /// The Test Run hub and its source, in DIR (made 0700; a non-empty DIR
    /// must be an earlier Test Run's). Prints `{"event":"ready",…}` or
    /// `{"event":"error",…}`, then serves until stdin closes or SIGTERM,
    /// and stops its source; DIR stays. DIR must be short: its sockets
    /// (`DIR/run/source.sock`) must stay under 104 bytes.
    Hub {
        #[arg(long)]
        home: PathBuf,
        #[arg(long)]
        log_level: Option<String>,
    },
    /// Calls `fake.testrun.METHOD` on DIR's source: catalog, load, play,
    /// pause, step, back, seek, take, restart, speed, state, input, wait. Prints the
    /// result on one line, or `{"error":{…}}` and exits 1.
    Ctl {
        #[arg(long)]
        home: PathBuf,
        method: String,
        /// The parameters (a JSON object).
        params: Option<String>,
    },
    /// The player's state now and one line per change, until stdin closes.
    Watch {
        #[arg(long)]
        home: PathBuf,
    },
}

#[derive(Subcommand)]
enum RelayCmd {
    /// Make the relay credential before the first deploy and print the
    /// commands (only its SHA-256 goes into the secrets or credentials
    /// file). `--kind selfhost` writes the self-hosted relay's kit.
    Prepare {
        #[arg(long, value_enum, default_value_t = relayctl::Kind::Cloudflare)]
        kind: relayctl::Kind,
        /// Self-hosted: the relay's URL (`https://relay.example.com`), for
        /// the kit's domain.
        #[arg(long)]
        url: Option<String>,
        /// Self-hosted: the server's ssh target (`user@host`) the commands name.
        #[arg(long)]
        ssh: Option<String>,
        /// Self-hosted: the server's architecture (the gateway copied).
        #[arg(long, value_parser = ["x86_64", "aarch64"], default_value = "x86_64")]
        arch: String,
    },
    /// Use the relay deployed at URL (the prepared credential, else a new one).
    Setup {
        #[arg(long)]
        url: String,
    },
    /// The relay setting and the listener's state (never the credential).
    Show,
    /// Make a new relay credential; `--finish` moves everyone to it.
    Rotate {
        #[arg(long)]
        finish: bool,
    },
    /// Stop using the relay.
    Remove,
    /// Ask the relay its version and whether it takes the credential.
    Check {
        /// Another URL than the one set up.
        #[arg(long)]
        url: Option<String>,
    },
    /// Join someone else's self-hosted relay as a member: makes this Mac's
    /// credential and prints only its hash and the text to send to the
    /// relay's operator; `relay check` sets it up once they added it.
    Join {
        #[arg(long)]
        url: String,
    },
    /// Prepare a relay set-up for the owner's coding agent and print the
    /// prompt to paste into it (it follows the bundled guide
    /// relay-setup.md). Never contains the credential or its hash.
    Prompt {
        #[arg(long, value_enum)]
        kind: relayctl::Kind,
        /// Self-hosted: operator (this Mac runs the server) or member (it
        /// joins someone else's).
        #[arg(long, value_enum, default_value_t = relayctl::Role::Operator)]
        role: relayctl::Role,
        /// The relay's URL, when known (`https://relay.example.com`).
        #[arg(long)]
        url: Option<String>,
        /// Self-hosted operator: the server's ssh target (`user@host`).
        #[arg(long)]
        ssh: Option<String>,
        /// Self-hosted operator: the relay's domain (instead of --url).
        #[arg(long)]
        domain: Option<String>,
        /// Self-hosted operator: the server's architecture.
        #[arg(long, value_parser = ["x86_64", "aarch64"], default_value = "x86_64")]
        arch: String,
        /// What the agent is asked to do: set up (default; with --kind and
        /// --role), or, for the relay this Mac has, rotate the credential,
        /// upgrade or remove it.
        #[arg(long, value_enum, default_value_t = relayctl::Task::Setup)]
        task: relayctl::Task,
        /// Print only the prompt (plain text), not the JSON.
        #[arg(long)]
        text: bool,
    },
    /// The self-hosted relay's users file (on the server, or a copy):
    /// list, add, put, set-hashes, disable, enable, remove. Hashes only.
    Users(relayusers::UsersArgs),
    /// Run the self-hosted relay (on the owner's server).
    Serve(relayserve::ServeArgs),
    /// Exit 0 when a relay on this host answers its health check.
    Health {
        #[arg(long, default_value = yahui_relay::serve::DEFAULT_LISTEN)]
        addr: String,
    },
}

#[derive(Subcommand)]
enum MachineHubCmd {
    /// The hub in the foreground (`sync` starts it detached).
    Run {
        #[arg(long)]
        home: PathBuf,
        #[command(flatten)]
        daemon: DaemonArgs,
    },
    /// Start the hub if needed, apply a manager's device registry (stdin),
    /// set listening; prints the hub's state.
    Sync {
        #[arg(long)]
        home: PathBuf,
        /// The managing hub's gateway id (its registry's name here).
        #[arg(long)]
        manager: String,
        #[arg(long, value_parser = ["on", "off"])]
        listen: String,
        #[arg(long)]
        port: Option<u16>,
        #[command(flatten)]
        daemon: DaemonArgs,
    },
    /// Stop this machine's hub.
    Stop {
        #[arg(long)]
        home: PathBuf,
    },
    /// A manager leaves (the Mac removed this machine): its registry,
    /// relay and listening wish go; with no manager left the hub and the
    /// source stop, and `--delete-files` removes Yahui's files.
    Forget {
        #[arg(long)]
        home: PathBuf,
        #[arg(long)]
        manager: String,
        #[arg(long)]
        delete_files: bool,
    },
}

#[derive(Subcommand)]
enum HubCtlCmd {
    /// Whether the hub runs, its version, listener, addresses and devices.
    Status,
    /// Start the hub unless it runs; replace one of another version.
    Start,
    /// Stop the hub (and this Mac's source with it).
    Stop,
    /// Allow devices to connect over the network, or not.
    Listen {
        #[arg(long, conflicts_with = "off")]
        on: bool,
        #[arg(long)]
        off: bool,
        #[arg(long)]
        port: Option<u16>,
    },
}

#[derive(Subcommand)]
enum DevicesCmd {
    List,
    /// Revoke a device; its connections are dropped at once.
    Revoke {
        #[arg(long)]
        id: String,
    },
    /// Rename a device.
    Rename {
        #[arg(long)]
        id: String,
        #[arg(long)]
        name: String,
    },
}

#[derive(Subcommand)]
enum MachinesCmd {
    /// The machines and their links.
    List,
    /// Add this Mac (the logged-in user's Herdr, default session).
    AddLocal {
        #[arg(long)]
        label: Option<String>,
        #[arg(long)]
        even_without_herdr: bool,
    },
    /// Add a machine over ssh (`user@host`).
    Add {
        #[arg(long)]
        target: String,
        #[arg(long)]
        label: Option<String>,
        #[arg(long, default_value = remote::DEFAULT_INSTALL_DIR)]
        install_dir: String,
        #[arg(long)]
        payload_dir: Option<PathBuf>,
        #[arg(long)]
        even_without_herdr: bool,
    },
    /// Allow (or not) paired devices to connect to this machine directly.
    Direct {
        #[arg(long)]
        id: String,
        #[arg(long, value_parser = ["on", "off"])]
        set: String,
    },
    /// "Reachable through relay" for one machine (step 3).
    Relay {
        #[arg(long)]
        id: String,
        #[arg(long, value_parser = ["on", "off"])]
        set: String,
    },
    /// Rename a machine.
    Rename {
        #[arg(long)]
        id: String,
        #[arg(long)]
        label: String,
    },
    /// The ssh machines this Mac's Herdr has saved (`herdr machine list
    /// --json`, read only), to offer in Add Machine; empty without Herdr.
    HerdrProfiles,
    /// Remove a machine; its remote files stay unless asked.
    Remove {
        #[arg(long)]
        id: String,
        #[arg(long)]
        delete_remote_files: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum BackendArg {
    Herdr,
    HerdrCore,
    Fake,
}

impl BackendArg {
    fn as_arg(self) -> &'static str {
        match self {
            BackendArg::Herdr => "herdr",
            BackendArg::HerdrCore => "herdr-core",
            BackendArg::Fake => "fake",
        }
    }
}

/// Daemon options; the bridge forwards them to a daemon it starts.
#[derive(Args, Clone, Debug)]
pub struct DaemonArgs {
    /// State store (identity, ID key, journal). Default: $XDG_STATE_HOME/yahui/source.
    #[arg(long)]
    state_dir: Option<PathBuf>,
    /// Cache directory (deletable). Default: $XDG_CACHE_HOME/yahui/source.
    #[arg(long)]
    cache_dir: Option<PathBuf>,
    /// Socket path. Default: $XDG_RUNTIME_DIR/yahui/source.sock, else <state-dir>/run/source.sock.
    #[arg(long)]
    socket: Option<PathBuf>,
    /// Runtime backend; repeat (or separate with commas) to serve several,
    /// e.g. `--backend herdr --backend herdr-core`. `fake` only alone.
    #[arg(long, value_enum, value_delimiter = ',', default_values_t = [BackendArg::Herdr])]
    backend: Vec<BackendArg>,
    /// Persist the fake backend's world here (`--backend fake` only).
    #[arg(long)]
    fake_world: Option<PathBuf>,
    /// Test Run: the fake backend plays recordings into this test home
    /// (`--backend fake` only; the home carries Test Run's marker).
    #[arg(long)]
    testrun_home: Option<PathBuf>,
    #[command(flatten)]
    herdr: yahui_backend_herdr::HerdrArgs,
    #[command(flatten)]
    core: yahui_backend_core::CoreArgs,
    /// error | warn | info | debug | trace. Default: $YAHUI_LOG, else info.
    #[arg(long)]
    log_level: Option<String>,
    /// Minimum time between two catalog refreshes (bursts are coalesced).
    #[arg(long, default_value_t = 50)]
    refresh_interval_ms: u64,
    /// Bound of each watch's queued events, in bytes.
    #[arg(long, default_value_t = 4 * 1024 * 1024)]
    watch_queue_bytes: usize,
    /// How long command.submit waits for the dispatch outcome.
    #[arg(long, default_value_t = 2_000)]
    submit_wait_ms: u64,
}

impl DaemonArgs {
    /// The selected backends, each once, in the order given.
    fn backends(&self) -> Vec<BackendArg> {
        let mut out: Vec<BackendArg> = Vec::new();
        for b in &self.backend {
            if !out.contains(b) {
                out.push(*b);
            }
        }
        out
    }

    /// The daemon's backend for these options.
    fn backend_choice(&self) -> Result<BackendChoice, String> {
        let provided = |b: BackendArg| -> Result<Arc<dyn Backend>, String> {
            match b {
                BackendArg::Herdr => self.herdr.backend(),
                BackendArg::HerdrCore => self.core.backend(),
                BackendArg::Fake => {
                    Err("--backend fake cannot be combined with another backend".into())
                }
            }
        };
        if self.testrun_home.is_some() && self.backends() != [BackendArg::Fake] {
            return Err("--testrun-home needs --backend fake".into());
        }
        match self.backends().as_slice() {
            [] => Err("no --backend".into()),
            [BackendArg::Fake] => Ok(BackendChoice::Fake {
                world: self.fake_world.clone(),
                testrun: self.testrun_home.clone(),
            }),
            [one] => Ok(BackendChoice::Provided(ProvidedBackend(provided(*one)?))),
            many => {
                let mut children = Vec::new();
                for b in many {
                    let kind = match b {
                        BackendArg::Herdr => BackendKind::Herdr,
                        BackendArg::HerdrCore => BackendKind::HerdrCore,
                        BackendArg::Fake => BackendKind::from("fake"),
                    };
                    children.push((kind, provided(*b)?));
                }
                let c = CompositeBackend::new(children)?;
                Ok(BackendChoice::Provided(ProvidedBackend(Arc::new(c))))
            }
        }
    }
}

pub struct Resolved {
    pub state_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub socket: PathBuf,
}

impl DaemonArgs {
    fn resolve(&self) -> Result<Resolved, String> {
        let abs = |p: PathBuf| -> Result<PathBuf, String> {
            if p.is_absolute() {
                Ok(p)
            } else {
                std::env::current_dir()
                    .map(|d| d.join(p))
                    .map_err(|e| e.to_string())
            }
        };
        let state_dir = abs(match &self.state_dir {
            Some(p) => p.clone(),
            None => yahui_source::config::default_state_dir()?,
        })?;
        let cache_dir = abs(match &self.cache_dir {
            Some(p) => p.clone(),
            None => yahui_source::config::default_cache_dir()?,
        })?;
        let socket = abs(match &self.socket {
            Some(p) => p.clone(),
            None => yahui_source::config::default_socket(&state_dir),
        })?;
        Ok(Resolved {
            state_dir,
            cache_dir,
            socket,
        })
    }

    /// The command line of a daemon equivalent to these options.
    pub fn daemon_argv(&self, r: &Resolved) -> Vec<std::ffi::OsString> {
        let mut v: Vec<std::ffi::OsString> = vec!["source".into()];
        let mut put = |k: &str, val: std::ffi::OsString| {
            v.push(k.into());
            v.push(val);
        };
        put("--state-dir", r.state_dir.clone().into());
        put("--cache-dir", r.cache_dir.clone().into());
        put("--socket", r.socket.clone().into());
        for b in self.backends() {
            put("--backend", b.as_arg().into());
        }
        if let Some(w) = &self.fake_world {
            put("--fake-world", w.clone().into());
        }
        if let Some(h) = &self.testrun_home {
            put("--testrun-home", h.clone().into());
        }
        if let Some(l) = &self.log_level {
            put("--log-level", l.into());
        }
        put(
            "--refresh-interval-ms",
            self.refresh_interval_ms.to_string().into(),
        );
        put(
            "--watch-queue-bytes",
            self.watch_queue_bytes.to_string().into(),
        );
        put("--submit-wait-ms", self.submit_wait_ms.to_string().into());
        v.extend(self.herdr.to_argv());
        v.extend(self.core.to_argv());
        v
    }
}

pub(crate) fn init_logging(level: Option<&str>) {
    let text = level
        .map(str::to_owned)
        .or_else(|| std::env::var("YAHUI_LOG").ok())
        .unwrap_or_else(|| "info".into());
    let filter = text.parse::<LevelFilter>().unwrap_or(LevelFilter::INFO);
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .with_max_level(filter)
        .init();
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match cli.cmd {
        Cmd::Source(args) => run_source(args),
        Cmd::Bridge {
            daemon,
            start_timeout_ms,
        } => bridge::run(&daemon, Duration::from_millis(start_timeout_ms)),
        Cmd::LocalBridge { dir, args } => localsrc::bridge(&dir, &args),
        Cmd::Hub { cmd } => yahui_hub::cli::main(cmd),
        Cmd::Stop {
            state_dir,
            timeout_ms,
        } => match daemonctl::stop(&state_dir, Duration::from_millis(timeout_ms)) {
            Ok(s) => {
                let v = match s {
                    daemonctl::Stopped::NotRunning => serde_json::json!({"stopped": false}),
                    daemonctl::Stopped::Stopped { pid } => {
                        serde_json::json!({"stopped": true, "pid": pid})
                    }
                    daemonctl::Stopped::Killed { pid } => {
                        serde_json::json!({"stopped": true, "pid": pid, "killed": true})
                    }
                };
                println!("{v}");
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("yahui-gateway stop: {e}");
                ExitCode::FAILURE
            }
        },
        Cmd::BuildInfo => {
            println!(
                "{}",
                serde_json::to_string(&remote::Build::this()).expect("serializes")
            );
            ExitCode::SUCCESS
        }
        Cmd::HerdrStatus => {
            println!("{}", herdr_status::status().to_json());
            ExitCode::SUCCESS
        }
        Cmd::AppHub { home, log_level } => match machines::Home::resolve(home.as_deref()) {
            Ok(h) => machines::app_hub(&h, log_level.as_deref()),
            Err(e) => {
                eprintln!("yahui-gateway app-hub: {e}");
                ExitCode::from(2)
            }
        },
        Cmd::MachineHub { cmd } => {
            let mh = |p: &std::path::Path| machinehub::MachineHome::new(p);
            let r = match cmd {
                MachineHubCmd::Run { home, daemon } => {
                    mh(&home).map(|h| machinehub::run(&h, daemon))
                }
                MachineHubCmd::Sync {
                    home,
                    manager,
                    listen,
                    port,
                    daemon,
                } => {
                    mh(&home).map(|h| machinehub::sync(&h, daemon, &manager, listen == "on", port))
                }
                MachineHubCmd::Stop { home } => mh(&home).map(|h| machinehub::stop(&h)),
                MachineHubCmd::Forget {
                    home,
                    manager,
                    delete_files,
                } => mh(&home).map(|h| machinehub::forget(&h, &manager, delete_files)),
            };
            r.unwrap_or_else(|e| {
                eprintln!("yahui-gateway machine-hub: {e}");
                ExitCode::from(2)
            })
        }
        Cmd::HubCtl { home, cmd } => {
            let home = match machines::Home::resolve(home.as_deref()) {
                Ok(h) => h,
                Err(e) => {
                    eprintln!("yahui-gateway hub-ctl: {e}");
                    return ExitCode::from(2);
                }
            };
            match cmd {
                HubCtlCmd::Status => hubctl::status(&home),
                HubCtlCmd::Start => hubctl::start(&home),
                HubCtlCmd::Stop => hubctl::stop(&home),
                HubCtlCmd::Listen { on, off, port } => {
                    if on == off {
                        eprintln!("yahui-gateway hub-ctl listen: give --on or --off");
                        return ExitCode::from(2);
                    }
                    hubctl::listen(&home, on, port)
                }
            }
        }
        Cmd::Pair {
            home,
            permission,
            ttl_secs,
        } => match machines::Home::resolve(home.as_deref()) {
            Ok(h) => hubctl::pair(&h, &permission, ttl_secs),
            Err(e) => {
                eprintln!("yahui-gateway pair: {e}");
                ExitCode::from(2)
            }
        },
        Cmd::Devices { home, cmd } => match machines::Home::resolve(home.as_deref()) {
            Ok(h) => match cmd {
                DevicesCmd::List => hubctl::devices_list(&h),
                DevicesCmd::Revoke { id } => hubctl::devices_revoke(&h, &id),
                DevicesCmd::Rename { id, name } => hubctl::devices_rename(&h, &id, &name),
            },
            Err(e) => {
                eprintln!("yahui-gateway devices: {e}");
                ExitCode::from(2)
            }
        },
        Cmd::LoginItem {
            home,
            launch_agents_dir,
            action,
        } => match machines::Home::resolve(home.as_deref()) {
            Ok(h) => hubctl::login_item(&h, &action, launch_agents_dir.as_deref()),
            Err(e) => {
                eprintln!("yahui-gateway login-item: {e}");
                ExitCode::from(2)
            }
        },
        Cmd::RemoteBridge {
            target,
            install_dir,
            payload_dir,
        } => remote::run_bridge(&target, &install_dir, payload_dir.as_deref()),
        Cmd::Machines { home, cmd } => {
            let home = match machines::Home::resolve(home.as_deref()) {
                Ok(h) => h,
                Err(e) => {
                    eprintln!("yahui-gateway machines: {e}");
                    return ExitCode::from(2);
                }
            };
            match cmd {
                MachinesCmd::List => machines::list(&home),
                MachinesCmd::AddLocal {
                    label,
                    even_without_herdr,
                } => machines::add_local(&home, label.as_deref(), even_without_herdr),
                MachinesCmd::Add {
                    target,
                    label,
                    install_dir,
                    payload_dir,
                    even_without_herdr,
                } => machines::add_ssh(
                    &home,
                    &target,
                    label.as_deref(),
                    &install_dir,
                    payload_dir.as_deref(),
                    even_without_herdr,
                ),
                MachinesCmd::Rename { id, label } => machines::rename(&home, &id, &label),
                MachinesCmd::Direct { id, set } => {
                    machines::set_direct_enabled(&home, &id, set == "on")
                }
                MachinesCmd::Relay { id, set } => {
                    machines::set_relay_enabled(&home, &id, set == "on")
                }
                MachinesCmd::HerdrProfiles => {
                    println!(
                        "{}",
                        serde_json::json!({"event": "herdr_profiles", "profiles": herdr_profiles::read()})
                    );
                    ExitCode::SUCCESS
                }
                MachinesCmd::Remove {
                    id,
                    delete_remote_files,
                } => machines::remove(&home, &id, delete_remote_files),
            }
        }
        Cmd::Testrun { cmd } => match cmd {
            TestrunCmd::Hub { home, log_level } => testrun::hub(&home, log_level.as_deref()),
            TestrunCmd::Ctl {
                home,
                method,
                params,
            } => testrun::ctl(&home, &method, params.as_deref()),
            TestrunCmd::Watch { home } => testrun::watch(&home),
        },
        Cmd::Relay {
            cmd: RelayCmd::Serve(a),
            ..
        } => relayserve::run(a),
        Cmd::Relay {
            cmd: RelayCmd::Health { addr },
            ..
        } => relayserve::health(&addr),
        Cmd::Relay {
            cmd: RelayCmd::Users(a),
            ..
        } => relayusers::run(a),
        Cmd::Relay { home, cmd } => {
            let home = match machines::Home::resolve(home.as_deref()) {
                Ok(h) => h,
                Err(e) => {
                    eprintln!("yahui-gateway relay: {e}");
                    return ExitCode::from(2);
                }
            };
            match cmd {
                RelayCmd::Prepare {
                    kind,
                    url,
                    ssh,
                    arch,
                } => relayctl::prepare(&home, kind, url.as_deref(), ssh.as_deref(), &arch),
                RelayCmd::Setup { url } => relayctl::setup(&home, &url),
                RelayCmd::Show => relayctl::show(&home),
                RelayCmd::Rotate { finish } => relayctl::rotate(&home, finish),
                RelayCmd::Remove => relayctl::remove(&home),
                RelayCmd::Check { url } => relayctl::check(&home, url.as_deref()),
                RelayCmd::Join { url } => relayctl::join(&home, &url),
                RelayCmd::Prompt {
                    kind,
                    role,
                    url,
                    ssh,
                    domain,
                    arch,
                    task,
                    text,
                } => relayctl::prompt(
                    &home,
                    relayctl::PromptArgs {
                        kind,
                        role,
                        url,
                        ssh,
                        domain,
                        arch,
                        task,
                        text,
                    },
                ),
                RelayCmd::Serve(_) | RelayCmd::Health { .. } | RelayCmd::Users(_) => {
                    unreachable!("above")
                }
            }
        }
    }
}

fn run_source(args: DaemonArgs) -> ExitCode {
    init_logging(args.log_level.as_deref());
    let r = match args.resolve() {
        Ok(r) => r,
        Err(e) => {
            eprintln!("yahui-gateway source: {e}");
            return ExitCode::from(2);
        }
    };
    let backend = match args.backend_choice() {
        Ok(b) => b,
        Err(e) => {
            eprintln!("yahui-gateway source: {e}");
            return ExitCode::from(2);
        }
    };
    let cfg = DaemonConfig {
        state_dir: r.state_dir,
        cache_dir: r.cache_dir,
        socket: r.socket,
        backend,
        engine: EngineConfig {
            min_refresh_interval: Duration::from_millis(args.refresh_interval_ms),
            watch_queue_bytes: args.watch_queue_bytes,
            home: yahui_source::config::user_home(),
        },
        source: SourceConfig {
            submit_wait: Duration::from_millis(args.submit_wait_ms),
            gateway_version: Some(version()),
            ..SourceConfig::default()
        },
    };
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    let r = rt.block_on(yahui_source::daemon::run(cfg));
    // A read the system still holds (a directory macOS protects, waiting
    // for the user's answer) must not keep the process alive.
    rt.shutdown_timeout(Duration::from_secs(1));
    match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(DaemonError::AlreadyRunning(what)) => {
            eprintln!("yahui-gateway source: a source daemon is already running ({what}); exiting");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("yahui-gateway source: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> DaemonArgs {
        let argv = ["yahui-gateway", "source"].iter().chain(args).copied();
        match Cli::parse_from(argv).cmd {
            Cmd::Source(a) => a,
            _ => unreachable!(),
        }
    }

    fn backends_of(argv: &[std::ffi::OsString]) -> Vec<String> {
        argv.windows(2)
            .filter(|w| w[0] == "--backend")
            .map(|w| w[1].to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn backend_selection_and_bridge_forwarding() {
        let r = Resolved {
            state_dir: "/s".into(),
            cache_dir: "/c".into(),
            socket: "/s/run/source.sock".into(),
        };
        // Default: Herdr alone, as before.
        let a = parse(&[]);
        assert_eq!(a.backends(), [BackendArg::Herdr]);
        assert_eq!(backends_of(&a.daemon_argv(&r)), ["herdr"]);
        // Repeated, comma-separated, duplicates folded; the bridge forwards the same set.
        let a = parse(&["--backend", "herdr", "--backend", "herdr-core,herdr"]);
        assert_eq!(a.backends(), [BackendArg::Herdr, BackendArg::HerdrCore]);
        let argv = a.daemon_argv(&r);
        assert_eq!(backends_of(&argv), ["herdr", "herdr-core"]);
        let mut again = vec![std::ffi::OsString::from("yahui-gateway")];
        again.extend(argv);
        match Cli::parse_from(again).cmd {
            Cmd::Source(b) => assert_eq!(b.backends(), a.backends()),
            _ => unreachable!(),
        }
        // Single backends keep their plain form; two make a composite.
        assert!(matches!(
            parse(&["--backend", "fake"]).backend_choice().unwrap(),
            BackendChoice::Fake { .. }
        ));
        assert!(matches!(
            parse(&["--backend", "herdr-core"])
                .backend_choice()
                .unwrap(),
            BackendChoice::Provided(_)
        ));
        assert!(matches!(
            a.backend_choice().unwrap(),
            BackendChoice::Provided(_)
        ));
        let e = parse(&["--backend", "fake,herdr"])
            .backend_choice()
            .unwrap_err();
        assert!(e.contains("fake"), "{e}");
        // Test Run: the fake backend with a test home, forwarded by the bridge.
        let a = parse(&["--backend", "fake", "--testrun-home", "/t/home"]);
        assert!(matches!(
            a.backend_choice().unwrap(),
            BackendChoice::Fake { testrun: Some(_), world: None }
        ));
        let argv = a.daemon_argv(&r);
        assert!(argv
            .windows(2)
            .any(|w| w[0] == "--testrun-home" && w[1] == "/t/home"));
        assert!(parse(&["--backend", "herdr", "--testrun-home", "/t"])
            .backend_choice()
            .is_err());
    }
}

/// Tests on a developer's Mac (debug builds only): `YAHUI_GATEWAY_TEST_LOOPBACK_ONLY`
/// makes the device listener see loopback interfaces only, so a test hub never
/// binds a LAN or Tailscale address (no firewall prompt, nothing reachable from
/// the network) and offers no `.local` name; the Simulator dials loopback.
#[cfg(debug_assertions)]
pub(crate) fn test_loopback_only(cfg: &mut yahui_hub::HubConfig) {
    if std::env::var_os("YAHUI_GATEWAY_TEST_LOOPBACK_ONLY").is_none() {
        return;
    }
    cfg.offer_loopback = true;
    cfg.names.clear();
    cfg.tailscale_cli.clear();
    cfg.interface_ips = std::sync::Arc::new(loopback_ips);
}

#[cfg(debug_assertions)]
fn loopback_ips() -> Vec<std::net::IpAddr> {
    vec![std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)]
}

#[cfg(all(test, debug_assertions))]
mod loopback_only_tests {
    #[test]
    fn loopback_only_lists_loopback_and_no_names() {
        let mut cfg = yahui_hub::HubConfig::new(std::env::temp_dir(), "127.0.0.1:0".parse().unwrap());
        cfg.names = vec!["mac.local".into()];
        // Set and read in this one test only.
        std::env::set_var("YAHUI_GATEWAY_TEST_LOOPBACK_ONLY", "1");
        super::test_loopback_only(&mut cfg);
        std::env::remove_var("YAHUI_GATEWAY_TEST_LOOPBACK_ONLY");
        assert!(cfg.offer_loopback && cfg.names.is_empty());
        let ips = (cfg.interface_ips)();
        assert!(!ips.is_empty() && ips.iter().all(|ip| ip.is_loopback()));
        assert_eq!(yahui_hub::addresses::listen_ips(&ips, true), ips);
    }
}
