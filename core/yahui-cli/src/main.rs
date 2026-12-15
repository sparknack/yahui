//! `yahui`: a scriptable reference client. It speaks only Yahui's protocols
//! to the hubs listed in `--hubs` (a file of invites), prints JSON on stdout
//! and logs on stderr.
//!
//! ```text
//! yahui --hubs invites.json machines [--wait-count N] [--watch]
//! yahui --hubs invites.json catalog <machine> [--watch [--full]] [--wait-workspace L] [--wait-tab L] [--wait EXPR]
//! yahui --hubs invites.json cmd <machine> <kind> --input '<json>' [--runtime SPEC] [--epoch E]
//! yahui --hubs invites.json worktrees <machine> <workspace>
//! yahui --hubs invites.json term screen|run|script|watch <machine> (--tab T|--terminal ID) ...
//! yahui --hubs invites.json agent <machine> <terminal|conversation> [--follow] [--json]
//! yahui --hubs invites.json agent send <machine> <terminal|conversation> (<text>|--stdin) [--attach FILE]... [--wait] [--force]
//! yahui --hubs invites.json agent attach <machine> <terminal|conversation> FILE...
//! yahui --hubs invites.json agent stop <machine> <terminal|conversation> [--wait]
//! yahui --hubs invites.json agent check|resolve <machine> <command_id>
//! yahui --hubs invites.json files ls|stat|cat|resolve|watch|stream <machine> ...
//! yahui --hubs invites.json git status|diff|show-side|watch <machine> --workspace W ...
//! yahui --hubs invites.json forward <machine> <remote_port> [--local N] [--for SECS]
//! yahui --hubs invites.json sidebar [--watch] [--order M1,M2] [--collapsed ID]...
//! yahui --hubs invites.json pair <pairing text> [--name N]
//! yahui --hubs invites.json probe --route direct|relay [--hub GATEWAY_ID] [--count N]
//! ```
//!
//! `pair` races the code's direct addresses and, when the code names a
//! relay, its one-time pairing rendezvous there (docs 02.08 "Pairing
//! through the relay"); a claim through the relay waits until the owner
//! approves it on the Mac, announced with
//! `{"event":"waiting_for_approval","message":"Waiting for approval on your Mac","timeout_secs"}`
//! before the final `{"paired":true,…}` line.
//!
//! `probe` connects to one hub of the file (the first, or `--hub`) over only
//! its direct addresses or only its relay, times the connection set-up and
//! `--count` round trips of `hub.ping`, and prints
//! `{"route","connect_ms","rtt_ms":{"n","median","max","min"}}` (no address,
//! URL or id). With `--log-level info` the relayed stream's message counts
//! are logged on stderr when it closes.
//!
//! `sidebar` watches the catalog of every machine, waits (at most
//! `--timeout`) until every reachable machine has a live catalog, and prints
//! `{"complete": bool, "sidebar": {shared_projects, machines, agents}}`, the
//! projection of `yahui_client::sidebar` (`--order`: preferred machine order
//! by id; `--collapsed`: collapsed node ids). With `--watch` it then prints
//! `{"type":"sidebar","at_ms","changes":{added,removed,changed,reordered},"sidebar"}`
//! whenever the projection changes.
//!
//! `term` opens one terminal view per invocation; see [`term`]. `files`:
//! read-only file browsing; see [`files`]. `git`: read-only Git changes;
//! see [`git`]. `forward`: a port forward until Ctrl-C; see [`forward`].
//!
//! A runtime SPEC (`cmd --runtime`, `term --session`) is a runtime id,
//! `<backend>/<session>`, or a session name or backend kind that only one
//! runtime has; see [`runtime`]. Without `--runtime`, `cmd` submits to the
//! runtime owning the entities its input names, else to the only runtime
//! that supports the kind (several → an error asking for `--runtime`).
//!
//! `<machine>` is a machine id, else the name `machines` prints for it
//! (`name`), its Herdr name (`herdr_name`) or its `label`, one that only
//! one machine has; `<workspace>` an id or label.
//! `--wait EXPR` is `revision=N` or `<collection>.<field>=<value>` (true when
//! some entity of the collection has that field equal to the value, e.g.
//! `workspaces.label=Docs`). Exit status: 0 success, 1 usage/connection
//! error or timeout, 3 a command whose final state is not `submitted`.
//!
//! `--watch` keeps running for `--timeout` seconds (0: until killed) after
//! the first output and prints one JSON line per change, each with `at_ms`
//! (milliseconds since the process started): `machines --watch` prints
//! `{"type":"machines","at_ms":N,"machines":[...]}` whenever the merged list
//! (reachability, routes, link states) changes; `catalog --watch --full`
//! adds the machine's whole catalog (`"snapshot"`) to every `reset` and
//! `patched` line.

use yahui_client::runtime;
use yahui_client::sidebar::{self, SidebarPrefs};
mod agent;
mod files;
mod forward;
mod git;
mod term;

use clap::{Parser, Subcommand};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;
use tracing::level_filters::LevelFilter;
use yahui_client::{Client, ClientOptions, Event, SubmitError};
use yahui_protocol::catalog::CatalogState;
use yahui_protocol::command::{ManagementCommand, ManagementSubmission};
use yahui_protocol::{MachineId, WorkspaceId};

#[derive(Parser)]
#[command(name = "yahui", version, about = "Yahui command-line client")]
struct Cli {
    /// File of invites (a JSON array, or one JSON object per line).
    #[arg(long)]
    hubs: PathBuf,
    /// Seconds to wait for a condition or a result.
    #[arg(long, default_value_t = 15.0, global = true)]
    timeout: f64,
    /// error | warn | info | debug | trace (stderr).
    #[arg(long, default_value = "warn", global = true)]
    log_level: String,
    #[command(subcommand)]
    cmd: Sub,
}

#[derive(Subcommand)]
enum Sub {
    /// The merged machine list.
    Machines {
        /// Wait until at least this many machines are reachable.
        #[arg(long)]
        wait_count: Option<usize>,
        /// Keep running and print the list again whenever it changes.
        #[arg(long)]
        watch: bool,
    },
    /// A machine's catalog snapshot (after an optional wait condition).
    Catalog {
        machine: String,
        /// Keep running and print one JSON line per change.
        #[arg(long)]
        watch: bool,
        /// With --watch: put the whole catalog on each reset/patched line.
        #[arg(long, requires = "watch")]
        full: bool,
        #[arg(long)]
        wait_workspace: Option<String>,
        #[arg(long)]
        wait_tab: Option<String>,
        /// `revision=N` or `<collection>.<field>=<value>`.
        #[arg(long)]
        wait: Option<String>,
    },
    /// Submit a management command and print its final record.
    Cmd {
        machine: String,
        kind: String,
        #[arg(long, default_value = "{}")]
        input: String,
        /// Runtime: id, `<backend>/<session>`, or a unique session name or
        /// backend kind. Default: the runtime owning the entities the input
        /// names, else the only runtime that supports `kind`.
        #[arg(long)]
        runtime: Option<String>,
        /// Send this `runtime_epoch` precondition instead of the catalog's
        /// current one (e.g. an epoch read before a backend restart).
        #[arg(long)]
        epoch: Option<String>,
    },
    /// Worktrees of a workspace's repository.
    Worktrees { machine: String, workspace: String },
    /// The sidebar projection over every machine (JSON).
    Sidebar {
        /// Keep running and print a line whenever the projection changes.
        #[arg(long)]
        watch: bool,
        /// Preferred machine order: comma-separated machine ids.
        #[arg(long, default_value = "")]
        order: String,
        /// A collapsed node id (repeatable).
        #[arg(long)]
        collapsed: Vec<String>,
    },
    /// The conversation of a terminal's agent (or of a conversation id):
    /// one line per item, or JSON lines with --json. `agent send|stop|
    /// check|resolve`: send to it (see the subcommands).
    #[command(args_conflicts_with_subcommands = true)]
    Agent {
        #[command(subcommand)]
        cmd: Option<agent::AgentCmd>,
        #[arg(required = true)]
        machine: Option<String>,
        /// A terminal id (its bound conversation) or a conversation id.
        #[arg(required = true)]
        target: Option<String>,
        /// Keep running and print items as they appear or change (until
        /// --timeout; 0 = forever).
        #[arg(long)]
        follow: bool,
        #[arg(long)]
        json: bool,
        /// Load every earlier page first.
        #[arg(long)]
        all: bool,
        /// Items in the first page (default 60, at most 200).
        #[arg(long)]
        limit: Option<u32>,
    },
    /// Read-only files: ls, stat, cat, resolve, watch, stream.
    Files {
        #[command(subcommand)]
        cmd: files::FilesCmd,
    },
    /// A port forward to the machine's loopback port, until Ctrl-C:
    /// prints the local URL, then one JSON line per change.
    Forward {
        machine: String,
        remote_port: u16,
        /// The local port (default: the remote one when free, else the next
        /// free one; below 1024: 10000 + port).
        #[arg(long)]
        local: Option<u16>,
        /// Stop after this many seconds (default: until Ctrl-C / SIGTERM).
        #[arg(long = "for")]
        duration: Option<f64>,
    },
    /// Read-only Git changes: status, diff, show-side, watch.
    Git {
        #[command(subcommand)]
        cmd: git::GitCmd,
    },
    /// Terminal views: screen, run, script, watch.
    Term {
        #[command(subcommand)]
        cmd: term::TermCmd,
    },
    /// Pair with a hub from its pairing text (`yahui-gateway pair`, the
    /// Mac's Add Device): makes a key pair and appends the credential to
    /// the `--hubs` file (0600; it holds the private key).
    Pair {
        text: String,
        #[arg(long, default_value = "yahui cli")]
        name: String,
    },
    /// Time connection set-up and `hub.ping` round trips to one hub over
    /// only its direct addresses or only its relay.
    Probe {
        /// direct | relay
        #[arg(long)]
        route: String,
        /// The hub's gateway id (default: the first in the file).
        #[arg(long)]
        hub: Option<String>,
        #[arg(long, default_value_t = 20)]
        count: usize,
    },
}

/// `probe`: one connection over the chosen route, then `count` pings.
async fn probe(
    hubs: &std::path::Path,
    route: &str,
    hub: Option<&str>,
    count: usize,
) -> Result<ExitCode, String> {
    use yahui_protocol::network::{LatencyKind, Meter};
    let invites = yahui_client::load_invites(hubs)?;
    let mut invite = match hub {
        Some(g) => invites.into_iter().find(|i| i.gateway_id == g),
        None => invites.into_iter().next(),
    }
    .ok_or("no such hub in --hubs")?;
    let mut opts = yahui_client::ConnectOptions::default();
    match route {
        "direct" => invite.relay = None,
        "relay" => {
            if invite.relay.is_none() {
                return Err("this hub has no relay in --hubs".into());
            }
            invite.addresses.clear();
            opts.relay_delay = Duration::ZERO;
            opts.timeout = Duration::from_secs(15);
        }
        _ => return Err("--route is direct or relay".into()),
    }
    let t0 = std::time::Instant::now();
    let (conn, _notes) = yahui_client::Connection::connect_metered(
        &invite,
        &opts,
        std::sync::Arc::new(Meter::new(LatencyKind::RoundTrip)),
    )
    .await
    .map_err(|e| e.to_string())?;
    let connect_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let mut rtts = Vec::with_capacity(count);
    for _ in 0..count {
        let t = std::time::Instant::now();
        conn.request(yahui_protocol::pairing::HUB_PING, json!({}))
            .await
            .map_err(|e| e.to_string())?;
        rtts.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    let route_used = conn.route();
    conn.close();
    drop(conn);
    // Lets the relayed stream log its counters as it closes.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let mut sorted = rtts.clone();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let r1 = |x: f64| (x * 10.0).round() / 10.0;
    let median = match sorted.len() {
        0 => 0.0,
        n if n % 2 == 1 => sorted[n / 2],
        n => (sorted[n / 2 - 1] + sorted[n / 2]) / 2.0,
    };
    print(&json!({
        "route": route_used,
        "connect_ms": r1(connect_ms),
        "rtt_ms": {
            "n": sorted.len(),
            "median": r1(median),
            "max": r1(sorted.last().copied().unwrap_or(0.0)),
            "min": r1(sorted.first().copied().unwrap_or(0.0)),
        },
    }));
    Ok(ExitCode::SUCCESS)
}

/// `pair`: the credential goes into the hubs file, never to stdout.
async fn pair(hubs: &std::path::Path, text: &str, name: &str) -> Result<ExitCode, String> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    // Through the relay the Mac approves first: say so while waiting.
    let invite = yahui_client::pair_observed(
        text,
        name,
        "cli",
        &yahui_client::ConnectOptions::default(),
        |p| match p {
            yahui_client::PairProgress::WaitingForApproval { timeout_secs } => {
                print(&json!({"event": "waiting_for_approval",
                              "message": "Waiting for approval on your Mac",
                              "timeout_secs": timeout_secs}))
            }
        },
    )
    .await
    .map_err(|e| e.to_string())?;
    let line = serde_json::to_string(&invite).expect("serializes");
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(hubs)
        .map_err(|e| format!("{}: {e}", hubs.display()))?;
    writeln!(f, "{line}").map_err(|e| e.to_string())?;
    print(&json!({"paired": true, "gateway_id": invite.gateway_id,
                  "device_id": invite.device_id, "permission": invite.permission}));
    Ok(ExitCode::SUCCESS)
}

fn init_logging(level: &str) {
    let filter = level.parse::<LevelFilter>().unwrap_or(LevelFilter::WARN);
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .with_max_level(filter)
        .init();
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    init_logging(&cli.log_level);
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    match rt.block_on(run(cli)) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("yahui: {e}");
            ExitCode::from(1)
        }
    }
}

fn print(v: &Value) {
    println!("{}", serde_json::to_string(v).expect("serializes"));
}

/// Milliseconds since the process started (for `--watch` lines).
fn at_ms(start: std::time::Instant) -> u64 {
    start.elapsed().as_millis() as u64
}

async fn run(cli: Cli) -> Result<ExitCode, String> {
    let start = std::time::Instant::now();
    if let Sub::Pair { text, name } = &cli.cmd {
        return pair(&cli.hubs, text, name).await;
    }
    if let Sub::Probe { route, hub, count } = &cli.cmd {
        return probe(&cli.hubs, route, hub.as_deref(), *count).await;
    }
    let invites = yahui_client::load_invites(&cli.hubs)?;
    if invites.is_empty() {
        return Err("no invites in --hubs".into());
    }
    let timeout = Duration::from_secs_f64(cli.timeout.max(0.0));
    let client = Client::start(invites.clone(), ClientOptions::default());
    // Do not act on a half-known world: no machine is resolved (and no route
    // selected) before every hub has answered once or the discovery limit
    // (ClientOptions::discovery_limit) has passed.
    client.wait_discovery().await;
    let out = match cli.cmd {
        Sub::Pair { .. } | Sub::Probe { .. } => unreachable!("handled before connecting"),
        Sub::Machines { wait_count, watch } => {
            let ok = client
                .wait_for(timeout, |c| match wait_count {
                    Some(n) => {
                        (c.machines().iter().filter(|m| m.reachable).count() >= n).then_some(())
                    }
                    None => Some(()),
                })
                .await;
            if ok.is_none() {
                return Err(format!(
                    "timed out waiting for machines; have {}",
                    serde_json::to_string(&client.machines()).unwrap()
                ));
            }
            // Subscribed before the first read: no change falls in between.
            let mut events = client.subscribe();
            let mut last = serde_json::to_value(client.machines()).unwrap();
            print(&last);
            if watch {
                let deadline = tokio::time::Instant::now() + timeout;
                loop {
                    let e = tokio::select! {
                        e = events.recv() => e,
                        _ = tokio::time::sleep_until(deadline), if !timeout.is_zero() => break,
                    };
                    match e {
                        Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                        Err(_) => break,
                    }
                    let now = serde_json::to_value(client.machines()).unwrap();
                    if now != last {
                        print(&json!({"type": "machines", "at_ms": at_ms(start), "machines": now}));
                        last = now;
                    }
                }
            }
            ExitCode::SUCCESS
        }
        Sub::Sidebar {
            watch,
            order,
            collapsed,
        } => {
            let prefs = SidebarPrefs {
                machine_order: order
                    .split(',')
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect(),
                collapsed: collapsed.into_iter().collect(),
                ..SidebarPrefs::default()
            };
            let watch_all = |c: &Client| {
                for m in c.machines() {
                    if c.catalog(&m.id).is_none() {
                        c.watch_catalog(&m.id);
                    }
                }
            };
            watch_all(&client);
            let mut events = client.subscribe();
            let complete = client
                .wait_for(timeout, |c| {
                    watch_all(c);
                    c.machines()
                        .iter()
                        .filter(|m| m.reachable)
                        .all(|m| c.catalog(&m.id).is_some_and(|v| !v.stale))
                        .then_some(())
                })
                .await
                .is_some();
            let mut last = client.sidebar(&prefs);
            print(&json!({"complete": complete, "sidebar": last}));
            if watch {
                let deadline = tokio::time::Instant::now() + timeout;
                loop {
                    let e = tokio::select! {
                        e = events.recv() => e,
                        _ = tokio::time::sleep_until(deadline), if !timeout.is_zero() => break,
                    };
                    match e {
                        Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                        Err(_) => break,
                    }
                    watch_all(&client);
                    let now = client.sidebar(&prefs);
                    let c = sidebar::changes(&last, &now);
                    if !c.is_empty() {
                        print(&json!({"type": "sidebar", "at_ms": at_ms(start),
                                      "changes": c, "sidebar": now}));
                        last = now;
                    }
                }
            }
            ExitCode::SUCCESS
        }
        Sub::Catalog {
            machine,
            watch,
            full,
            wait_workspace,
            wait_tab,
            wait,
        } => {
            let m = resolve(&client, &machine, timeout).await?;
            client.watch_catalog(&m);
            let cond = Condition::new(wait_workspace, wait_tab, wait)?;
            let mut events = client.subscribe();
            let state = client
                .wait_for(timeout, |c| {
                    c.catalog(&m)
                        .filter(|v| !v.stale && cond.holds(&v.state))
                        .map(|v| v.state)
                })
                .await
                .ok_or_else(|| format!("timed out waiting for the catalog of {machine}"))?;
            print(&serde_json::to_value(state.to_snapshot()).unwrap());
            if watch {
                let deadline = tokio::time::Instant::now() + timeout;
                loop {
                    let e = tokio::select! {
                        e = events.recv() => e,
                        _ = tokio::time::sleep_until(deadline), if !timeout.is_zero() => break,
                    };
                    let snapshot = || {
                        client
                            .catalog(&m)
                            .map(|v| serde_json::to_value(v.state.to_snapshot()).unwrap())
                    };
                    let mut line = match e {
                        Ok(Event::CatalogReset {
                            machine,
                            hub,
                            revision,
                        }) if machine == m => {
                            let mut l = json!({"type": "reset", "hub": hub, "revision": revision});
                            if full {
                                l["snapshot"] = snapshot().unwrap_or(Value::Null);
                            }
                            l
                        }
                        Ok(Event::CatalogPatched { machine, revision }) if machine == m => {
                            let mut l = json!({"type": "patched", "revision": revision});
                            if full {
                                l["snapshot"] = snapshot().unwrap_or(Value::Null);
                            }
                            l
                        }
                        Ok(Event::CatalogResync { machine, reason }) if machine == m => {
                            json!({"type": "resync", "reason": reason})
                        }
                        Ok(Event::RouteChanged { machine, hub }) if machine == m => {
                            json!({"type": "route", "hub": hub})
                        }
                        Ok(_) => continue,
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(_) => break,
                    };
                    line["at_ms"] = json!(at_ms(start));
                    print(&line);
                }
            }
            ExitCode::SUCCESS
        }
        Sub::Cmd {
            machine,
            kind,
            input,
            runtime,
            epoch,
        } => {
            let m = resolve(&client, &machine, timeout).await?;
            let input: Value = serde_json::from_str(&input).map_err(|e| format!("--input: {e}"))?;
            let command = ManagementCommand::parse(&kind, &input)
                .map_err(|e| format!("--input for {kind}: {e}"))?
                .ok_or_else(|| format!("{kind} is not a management command"))?;
            client.watch_catalog(&m);
            let state = catalog(&client, &m, timeout).await?;
            let rt = runtime::for_command(&state, runtime.as_deref(), &command)?;
            let submitted = match epoch {
                None => client.submit(&m, &rt.id, command, timeout).await,
                Some(epoch) => {
                    let params = ManagementSubmission {
                        machine_id: m.clone(),
                        command_id: yahui_client::new_command_id(),
                        runtime_id: rt.id.clone(),
                        runtime_epoch: epoch,
                        command,
                    }
                    .to_params();
                    client.submit_params(params, timeout).await
                }
            };
            match submitted {
                Ok(out) => {
                    let ok = out.command.state.as_str() == "submitted";
                    print(&serde_json::to_value(&out.command).unwrap());
                    if ok {
                        ExitCode::SUCCESS
                    } else {
                        ExitCode::from(3)
                    }
                }
                Err(SubmitError::Refused(e)) => {
                    return Err(format!(
                        "refused: {}",
                        e.api()
                            .map(|a| serde_json::to_string(&a).unwrap())
                            .unwrap_or_else(|| e.to_string())
                    ))
                }
                Err(e) => return Err(e.to_string()),
            }
        }
        Sub::Term { cmd } => term::run(&client, cmd, timeout).await,
        Sub::Files { cmd } => {
            let m = resolve(&client, cmd.machine(), timeout).await?;
            files::run(&client, &m, cmd, timeout).await?
        }
        Sub::Git { cmd } => {
            let m = resolve(&client, cmd.machine(), timeout).await?;
            git::run(&client, &m, cmd, timeout).await?
        }
        Sub::Forward {
            machine,
            remote_port,
            local,
            duration,
        } => {
            let m = resolve(&client, &machine, timeout).await?;
            // The route must be selected before a forward can be made.
            client
                .wait_for(timeout, |c| c.route_conn(&m))
                .await
                .ok_or_else(|| format!("no route to machine {machine}"))?;
            let d = duration
                .filter(|d| *d > 0.0)
                .map(Duration::from_secs_f64);
            forward::run(&client, &m, remote_port, local, d).await?
        }
        Sub::Agent { cmd: Some(cmd), .. } => {
            let m = resolve(&client, cmd.machine(), timeout).await?;
            ExitCode::from(agent::run_cmd(&client, &m, cmd, timeout).await?)
        }
        Sub::Agent {
            cmd: None,
            machine,
            target,
            follow,
            json,
            all,
            limit,
        } => {
            let m = resolve(&client, &machine.unwrap_or_default(), timeout).await?;
            let opts = agent::Opts {
                target: target.unwrap_or_default(),
                follow,
                json,
                all,
                limit,
            };
            agent::run(&client, &m, opts, timeout).await?;
            ExitCode::SUCCESS
        }
        Sub::Worktrees { machine, workspace } => {
            let m = resolve(&client, &machine, timeout).await?;
            client.watch_catalog(&m);
            let state = catalog(&client, &m, timeout).await?;
            let ws = state
                .workspaces()
                .find(|w| w.id.as_str() == workspace || w.label == workspace)
                .ok_or_else(|| format!("no workspace {workspace}"))?;
            let r = client
                .worktrees(&m, &ws.runtime_id, &WorkspaceId::from(ws.id.as_str()))
                .await
                .map_err(|e| format!("worktree.list: {e}"))?;
            // Every field, also the false flags and unknown (null) facts the
            // wire omits.
            let rows: Vec<serde_json::Value> = r
                .worktrees
                .iter()
                .map(|w| {
                    serde_json::json!({
                        "path": w.path, "branch": w.branch, "workspace_id": w.workspace_id,
                        "is_main": w.is_main, "is_linked": w.is_linked, "detached": w.detached,
                        "bare": w.bare, "prunable": w.prunable, "dirty": w.dirty,
                        "changes": w.changes, "last_commit_at": w.last_commit_at,
                    })
                })
                .collect();
            print(&serde_json::json!({ "worktrees": rows }));
            ExitCode::SUCCESS
        }
    };
    // What the hubs said this run (new addresses, a relay set up or rotated
    // after pairing, machine hubs from a directory) is kept for the next
    // start, so a start with no direct route can still use the relay.
    keep_invites(&cli.hubs, &invites, &client.hub_invites());
    client.shutdown();
    Ok(out)
}

/// Rewrites the hubs file with `now` when it differs from what was loaded
/// (`was`): written beside it and renamed over it, mode 0600 (device keys).
fn keep_invites(path: &std::path::Path, was: &[yahui_client::Invite], now: &[yahui_client::Invite]) {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let ser = |v: &[yahui_client::Invite]| v.iter().map(|i| serde_json::to_string(i).expect("serializes")).collect::<Vec<_>>();
    let lines = ser(now);
    if now.is_empty() || lines == ser(was) {
        return;
    }
    let tmp = path.with_extension("tmp");
    let r = std::fs::OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .mode(0o600)
        .open(&tmp)
        .and_then(|mut f| f.write_all((lines.join("\n") + "\n").as_bytes()))
        .and_then(|_| std::fs::rename(&tmp, path));
    if let Err(e) = r {
        tracing::warn!(path = %path.display(), "could not keep the hubs' credentials: {e}");
    }
}

async fn resolve(client: &Client, s: &str, timeout: Duration) -> Result<MachineId, String> {
    client
        .wait_for(timeout, |c| c.resolve_machine(s))
        .await
        .ok_or_else(|| format!("no machine {s} (by id, or a unique name, Herdr name or label)"))
}

async fn catalog(
    client: &Client,
    m: &MachineId,
    timeout: Duration,
) -> Result<CatalogState, String> {
    client
        .wait_for(timeout, |c| {
            c.catalog(m).filter(|v| !v.stale).map(|v| v.state)
        })
        .await
        .ok_or_else(|| format!("timed out waiting for the catalog of {m}"))
}

/// A wait condition on a catalog.
struct Condition {
    workspace: Option<String>,
    tab: Option<String>,
    expr: Option<(String, String, String)>,
    revision: Option<u64>,
}

impl Condition {
    fn new(
        workspace: Option<String>,
        tab: Option<String>,
        wait: Option<String>,
    ) -> Result<Condition, String> {
        let mut c = Condition {
            workspace,
            tab,
            expr: None,
            revision: None,
        };
        if let Some(w) = wait {
            let (lhs, rhs) = w
                .split_once('=')
                .ok_or_else(|| format!("--wait {w:?}: expected <path>=<value>"))?;
            if lhs == "revision" {
                c.revision = Some(rhs.parse().map_err(|e| format!("--wait revision: {e}"))?);
            } else {
                let (coll, field) = lhs.split_once('.').ok_or_else(|| {
                    format!("--wait {w:?}: expected <collection>.<field>=<value>")
                })?;
                c.expr = Some((coll.to_owned(), field.to_owned(), rhs.to_owned()));
            }
        }
        Ok(c)
    }

    fn holds(&self, s: &CatalogState) -> bool {
        if let Some(l) = &self.workspace {
            if !s.workspaces().any(|w| &w.label == l) {
                return false;
            }
        }
        if let Some(l) = &self.tab {
            if !s.tabs().any(|t| &t.label == l) {
                return false;
            }
        }
        if let Some(r) = self.revision {
            if s.revision().to_u64().unwrap_or(0) < r {
                return false;
            }
        }
        if let Some((coll, field, value)) = &self.expr {
            let snap = serde_json::to_value(s.to_snapshot()).unwrap();
            let Some(items) = snap.get(coll).and_then(Value::as_array) else {
                return false;
            };
            return items.iter().any(|it| match it.get(field) {
                Some(Value::String(x)) => x == value,
                Some(other) => serde_json::from_str::<Value>(value).is_ok_and(|v| &v == other),
                None => false,
            });
        }
        true
    }
}
