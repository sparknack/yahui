//! The client object and the two client-wide event streams.

use crate::error::FfiError;
use crate::records::*;
use crate::rt::Rt;
use crate::view::TerminalView;
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{broadcast, Notify};
use yahui_client::{
    new_command_id, Client, ClientOptions, ConnectOptions, Event, SubmitError, Target, ViewOptions,
    ViewSize,
};
use yahui_client::trace::scope;
use yahui_protocol::command::{CommandSubmitParams, CommandTarget, Preconditions};
use yahui_protocol::{CommandId, MachineId, RuntimeId, TraceId, WorkspaceId};

/// A latch: set once, wakes every waiter.
#[derive(Default)]
pub(crate) struct Stop {
    set: AtomicBool,
    notify: Notify,
}

impl Stop {
    pub(crate) fn stop(&self) {
        self.set.store(true, Ordering::SeqCst);
        self.notify.notify_waiters();
    }

    pub(crate) fn is_set(&self) -> bool {
        self.set.load(Ordering::SeqCst)
    }

    pub(crate) async fn wait(&self) {
        loop {
            let n = self.notify.notified();
            tokio::pin!(n);
            n.as_mut().enable();
            if self.is_set() {
                return;
            }
            n.await;
        }
    }
}

fn ms(v: u32) -> Duration {
    Duration::from_millis(u64::from(v.max(1)))
}

/// One Yahui client over a set of hub invites. See the crate docs.
#[derive(uniffi::Object)]
pub struct YahuiClient {
    rt: Arc<Rt>,
    client: Client,
    stop: Arc<Stop>,
    view_opts: ViewOptions,
    /// The `app.cold_start` trace begun at the start (`cold_start_trace`).
    pub(crate) cold_start: Option<TraceId>,
}

impl Drop for YahuiClient {
    fn drop(&mut self) {
        let _g = self.rt.handle().enter();
        self.client.shutdown();
        self.stop.stop();
    }
}

impl YahuiClient {
    pub(crate) fn rt(&self) -> &Arc<Rt> {
        &self.rt
    }

    pub(crate) fn inner_client(&self) -> &Client {
        &self.client
    }

    pub(crate) fn stop_latch(&self) -> Arc<Stop> {
        self.stop.clone()
    }

    fn machine_id(&self, id: &str) -> Result<MachineId, FfiError> {
        let m = MachineId::from(id);
        self.client
            .machine(&m)
            .map(|_| m)
            .ok_or_else(|| FfiError::NotFound {
                message: format!("machine {id}"),
            })
    }
}

#[uniffi::export]
impl YahuiClient {
    /// Starts a client from invite text (a JSON array, or one JSON object
    /// per line). Connections start at once; see `wait_discovery`.
    #[uniffi::constructor]
    pub fn new(invites_json: String, config: ClientConfig) -> Result<Arc<Self>, FfiError> {
        let invites = yahui_client::parse_invites(&invites_json).map_err(FfiError::invalid)?;
        Self::start(invites, config)
    }

    /// Starts a client from parsed invites.
    #[uniffi::constructor]
    pub fn from_invites(invites: Vec<Invite>, config: ClientConfig) -> Result<Arc<Self>, FfiError> {
        Self::start(invites.into_iter().map(Into::into).collect(), config)
    }

    /// Closes every connection and stops reconnecting; pending `next…`
    /// calls of the client's streams return `nil`. Open views end
    /// (`client_shutdown`).
    pub fn shutdown(&self) {
        let _g = self.rt.handle().enter();
        self.client.shutdown();
        self.stop.stop();
    }

    /// Every hub has answered once, or the discovery limit passed. Routes
    /// (and so catalogs, commands and views) exist only from then on.
    pub fn discovery_settled(&self) -> bool {
        self.client.discovery_settled()
    }

    /// Waits until `discovery_settled` (at most the discovery limit).
    pub async fn wait_discovery(&self) -> Result<(), FfiError> {
        let c = self.client.clone();
        self.rt.run(async move { c.wait_discovery().await }).await
    }

    /// The configured hubs, in invite order.
    pub fn hubs(&self) -> Vec<HubStatus> {
        (0..self.client.hub_count())
            .filter_map(|i| Some((i, self.client.hub_invite(i)?)))
            .map(|(i, inv)| {
                let live = self.client.hub_connection(i).filter(|c| !c.is_closed());
                (i, inv, live)
            })
            .map(|(i, inv, live)| HubStatus {
                index: i as u32,
                gateway_id: inv.gateway_id.clone(),
                manager: inv.manager.clone(),
                retired: self.client.hub_retired(i),
                connected: live.is_some(),
                route: live.map(|c| c.route().to_owned()).unwrap_or_default(),
                last_error: self.client.hub_error(i),
                address: self.client.hub_address(i),
                refusal: self.client.hub_refusal(i),
                addresses: self
                    .client
                    .hub_invite(i)
                    .map(|v| v.addresses)
                    .unwrap_or_default(),
            })
            .collect()
    }

    /// Renames this device on hub `hub` (the Mac it paired with).
    pub async fn rename_this_device(&self, hub: u32, name: String) -> Result<(), FfiError> {
        let c = self.client.clone();
        self.rt
            .run(async move { c.rename_this_device(hub as usize, &name).await })
            .await?
            .map_err(FfiError::from)
    }

    /// Every hub credential in use, machine hubs from directories
    /// included (save after `HubAdded`, `HubRetired`, `HubAddresses`).
    /// Contains device keys: Keychain only.
    pub fn hub_invites(&self) -> Vec<Invite> {
        self.client.hub_invites().into_iter().map(Invite::from).collect()
    }

    /// Hub `index`'s credential with its current address list (to save
    /// after `HubAddresses`). Contains the device key: Keychain only.
    pub fn hub_invite(&self, index: u32) -> Option<Invite> {
        self.client.hub_invite(index as usize).map(Invite::from)
    }

    /// The device's network changed (path monitor): unconnected hubs are
    /// dialled at once on every address, connected ones are pinged and
    /// re-dialled when they do not answer within two seconds.
    pub fn network_changed(&self) {
        let _g = self.rt.handle().enter();
        self.client
            .network_changed(std::time::Duration::from_secs(2));
    }

    /// The merged machine list (a machine once seen stays, unreachable).
    pub fn machines(&self) -> Vec<Machine> {
        self.client.machines().iter().map(Machine::from).collect()
    }

    /// The newest rate-limit reading of every provider (an agent kind on one
    /// machine) the watched conversations gave, by machine then agent kind.
    /// Changes come as `UsageChanged`.
    pub fn usage(&self) -> Vec<ProviderUsageRecord> {
        self.client
            .usage()
            .iter()
            .map(ProviderUsageRecord::from)
            .collect()
    }

    /// The user removed this machine (the Mac app's Remove…): it leaves the
    /// list once no hub lists it, instead of staying as unreachable.
    pub fn forget_machine(&self, machine_id: String) {
        self.client.forget_machine(&MachineId::from(machine_id));
    }

    /// The links of every connected hub that never reached their source
    /// (no machine yet), in hub order.
    pub fn unresolved_machines(&self) -> Vec<UnresolvedMachine> {
        self.client
            .unresolved()
            .iter()
            .map(UnresolvedMachine::from)
            .collect()
    }

    pub fn machine(&self, machine_id: String) -> Option<Machine> {
        self.client
            .machine(&MachineId::from(machine_id))
            .as_ref()
            .map(Machine::from)
    }

    /// A machine id by id, else by a name shown, a Herdr name or a label
    /// that only one machine has.
    pub fn resolve_machine(&self, id_or_label: String) -> Option<String> {
        self.client
            .resolve_machine(&id_or_label)
            .map(|m| m.to_string())
    }

    /// Starts keeping the machine's catalog (changes arrive on
    /// `catalog_events`). Idempotent.
    pub fn watch_catalog(&self, machine_id: String) -> Result<(), FfiError> {
        let m = self.machine_id(&machine_id)?;
        let _g = self.rt.handle().enter();
        self.client.watch_catalog(&m);
        Ok(())
    }

    /// Stops keeping the machine's catalog and closes its watch.
    pub fn unwatch_catalog(&self, machine_id: String) {
        let _g = self.rt.handle().enter();
        self.client.unwatch_catalog(&MachineId::from(machine_id));
    }

    /// The kept catalog of a watched machine (`None` before its first
    /// snapshot or when not watched).
    pub fn catalog(&self, machine_id: String) -> Option<Catalog> {
        self.client
            .catalog_shared(&MachineId::from(machine_id))
            .map(|c| Catalog::of(&c.state, c.hub, c.stale))
    }

    /// One per watched machine and consumer, so a second window cannot
    /// consume another window's updates.
    pub fn catalog_reader(&self, machine_id: String) -> Arc<CatalogReader> {
        Arc::new(CatalogReader {
            client: self.client.clone(),
            machine: MachineId::from(machine_id),
            last: Default::default(),
        })
    }

    /// Submits one command (`kind`, e.g. `workspace.create`, with its input
    /// as a JSON object) to a runtime of the machine, with the runtime epoch
    /// of the kept catalog (watched if needed), and waits for its final
    /// record at most `timeout_ms`. A fresh command id is generated; the
    /// library never resubmits. Errors are local refusals (unknown
    /// machine, invalid input, no runtime, no route); a refusal by the hub or
    /// source is a `Rejected` result. `trace`: the latency trace this is part
    /// of (`trace_begin`).
    #[uniffi::method(default(trace = None))]
    pub async fn submit(
        &self,
        machine_id: String,
        kind: String,
        input_json: String,
        runtime: RuntimeSelection,
        timeout_ms: u32,
        trace: Option<String>,
    ) -> Result<SubmitResult, FfiError> {
        let input: Value = serde_json::from_str(&input_json)
            .map_err(|e| FfiError::invalid(format!("input is not JSON: {e}")))?;
        if !input.is_object() {
            return Err(FfiError::invalid("input must be a JSON object"));
        }
        let m = self.machine_id(&machine_id)?;
        let c = self.client.clone();
        let timeout = ms(timeout_ms);
        self.rt
            .run(scope(trace.map(TraceId::from), async move {
                c.watch_catalog(&m);
                let state = c
                    .wait_for(timeout, |c| c.catalog(&m).map(|v| v.state))
                    .await
                    .ok_or_else(|| FfiError::Timeout {
                        message: format!("no catalog of machine {m}"),
                    })?;
                let spec = match &runtime {
                    RuntimeSelection::Automatic => None,
                    RuntimeSelection::Spec(s) => Some(s.as_str()),
                };
                let rt = yahui_client::runtime::for_input(&state, spec, &kind, &input)
                    .map_err(FfiError::invalid)?;
                let params = CommandSubmitParams {
                    machine_id: m.clone(),
                    command_id: new_command_id(),
                    kind: kind.clone(),
                    target: CommandTarget {
                        terminal_id: if kind == "agent.verify_session" { input.get("terminal_id").and_then(Value::as_str).map(Into::into) } else { None },
                        runtime_id: Some(rt.id.clone()),
                        ..Default::default()
                    },
                    preconditions: Preconditions {
                        runtime_epoch: Some(rt.epoch.clone()),
                        extra: Map::new(),
                    },
                    input,
                };
                let id = params.command_id.to_string();
                let result = |status,
                              command: Option<CommandRecord>,
                              err: Option<(String, String)>,
                              api: Option<yahui_protocol::error::ApiError>| {
                    SubmitResult::new(id.clone(), rt.id.to_string(), status, command, err, api)
                };
                use yahui_protocol::command::CommandState as S;
                match c.submit_params(params, timeout).await {
                    Ok(o) => {
                        let status = match o.command.state {
                            S::Submitted => SubmitStatus::Accepted,
                            S::Failed => SubmitStatus::Rejected,
                            _ => SubmitStatus::OutcomeUnknown,
                        };
                        Ok(result(status, Some((&o.command).into()), None, None))
                    }
                    Err(SubmitError::Refused(e)) => {
                        let (code, message, _) = crate::error::call_error_parts(&e);
                        let api = match &e {
                            yahui_client::CallError::Rpc(r) => r.api_error(),
                            _ => None,
                        };
                        Ok(result(SubmitStatus::Rejected, None, Some((code, message)), api))
                    }
                    Err(SubmitError::NotDelivered(_)) => Ok(result(
                        SubmitStatus::Rejected,
                        None,
                        Some((
                            "not_delivered".into(),
                            "the submission never reached the source".into(),
                        )),
                        None,
                    )),
                    Err(SubmitError::Timeout { last, .. }) => Ok(result(
                        SubmitStatus::OutcomeUnknown,
                        last.as_deref().map(CommandRecord::from),
                        Some(("timeout".into(), "no final state in time".into())),
                        None,
                    )),
                    Err(SubmitError::NoRoute(m)) => Err(FfiError::NoRoute {
                        machine_id: m.to_string(),
                    }),
                    Err(SubmitError::Other(message)) => Err(FfiError::Internal { message }),
                }
            }))
            .await?
    }

    /// The ids of the commands the library follows now (`submit` returned
    /// `tracked: true` and no `CommandResolved` / `CommandUnconfirmed` was
    /// emitted for them yet). A consumer that lost events (`Lagged`) checks
    /// its own pending commands against this.
    pub fn followed_commands(&self) -> Vec<String> {
        self.client
            .followed_commands()
            .iter()
            .map(|c| c.to_string())
            .collect()
    }

    /// The journal record of a command (`command.get`).
    pub async fn command_get(
        &self,
        machine_id: String,
        command_id: String,
    ) -> Result<CommandRecord, FfiError> {
        let m = self.machine_id(&machine_id)?;
        let c = self.client.clone();
        self.rt
            .run(async move {
                c.command_get(&m, &CommandId::from(command_id))
                    .await
                    .map(|r| CommandRecord::from(&r))
                    .map_err(FfiError::from)
            })
            .await?
    }

    /// `command.resolve` of a management command whose outcome is unknown
    /// (Unblock on a launch's message, `launch.send`): the terminal it held
    /// takes input again. Nothing is resent. The result is the record.
    /// `trace`: the latency trace this is part of.
    #[uniffi::method(default(trace = None))]
    pub async fn command_resolve(
        &self,
        machine_id: String,
        command_id: String,
        trace: Option<String>,
    ) -> Result<CommandRecord, FfiError> {
        let m = self.machine_id(&machine_id)?;
        let c = self.client.clone();
        self.rt
            .run(scope(trace.map(TraceId::from), async move {
                c.command_resolve(&m, &CommandId::from(command_id))
                    .await
                    .map(|r| CommandRecord::from(&r))
                    .map_err(FfiError::from)
            }))
            .await?
    }

    /// The checkouts of a workspace's repository (`worktree.list`).
    pub async fn worktrees(
        &self,
        machine_id: String,
        runtime_id: String,
        workspace_id: String,
    ) -> Result<Vec<Worktree>, FfiError> {
        let m = self.machine_id(&machine_id)?;
        let c = self.client.clone();
        self.rt
            .run(async move {
                let r = c
                    .worktrees(
                        &m,
                        &RuntimeId::from(runtime_id),
                        &WorkspaceId::from(workspace_id),
                    )
                    .await?;
                Ok(r.worktrees.into_iter().map(Worktree::from).collect())
            })
            .await?
    }

    /// Recent: the workspaces shown in the last 24 hours on any device, from
    /// every kept catalog's `shown_at` (an unreachable machine's last known
    /// times too) and `own` (this device's visits), each with the later of
    /// the two times; the latest first. A visit of a machine whose source
    /// keeps no times counts as it is.
    pub fn recent_workspaces(&self, own: Vec<WorkspaceVisit>, now_ms: i64) -> Vec<WorkspaceVisit> {
        let own: Vec<yahui_client::recent::Shown> = own.into_iter().map(Into::into).collect();
        self.client.recent(&own, now_ms).into_iter().map(Into::into).collect()
    }

    /// The search over every machine this client knows (`yahui_client::search`):
    /// `query`'s hits, ranked, at most `limit` (none: all); an empty query
    /// finds nothing (the field shows `places`). `prefs`: the sidebar's
    /// (which projects are shared); `own`: this device's visits.
    pub fn search(
        &self,
        query: String,
        prefs: crate::sidebar::SidebarPrefs,
        own: Vec<WorkspaceVisit>,
        limit: Option<u32>,
    ) -> Vec<crate::search::SearchHit> {
        let own: Vec<yahui_client::recent::Shown> = own.into_iter().map(Into::into).collect();
        self.client
            .search(&query, &prefs.into(), &own, limit.map(|l| l as usize))
            .into_iter()
            .map(Into::into)
            .collect()
    }

    /// One of the empty search field's lists (`yahui_client::search::places`):
    /// Recent without the place the window shows, or Nearby with the index
    /// of its line. `current`: the workspace the window shows; `own`: this
    /// device's visits, at `now_ms`.
    pub fn places(
        &self,
        list: crate::search::PlaceList,
        prefs: crate::sidebar::SidebarPrefs,
        own: Vec<WorkspaceVisit>,
        now_ms: i64,
        current: Option<crate::search::PlaceRef>,
    ) -> crate::search::Places {
        let own: Vec<yahui_client::recent::Shown> = own.into_iter().map(Into::into).collect();
        let current = current.map(|c| (MachineId::from(c.machine_id), WorkspaceId::from(c.workspace_id)));
        self.client
            .places(list.into(), &prefs.into(), &own, now_ms, current.as_ref().map(|(m, w)| (m, w)))
            .into()
    }

    /// This device shows the workspace now (`workspace.shown`), sent in the
    /// background only to a runtime that lists it and at most once a minute
    /// per workspace; never retried. Called where a visit is recorded (the
    /// workspace a window or the pane screen shows), never for a preload, a
    /// peek or a background refresh.
    pub fn workspace_shown(&self, machine_id: String, workspace_id: String) {
        let c = self.client.clone();
        self.rt.handle().spawn(async move {
            let _ = c
                .workspace_shown(&MachineId::from(machine_id), &WorkspaceId::from(workspace_id))
                .await;
        });
    }

    /// Opens a terminal view of a tab or terminal over the machine's
    /// selected route (`cols` × `rows`: the tab area, or the terminal;
    /// `theme`: the client's terminal theme, which the view has from its
    /// first native connection on and keeps for its reopens; a later change
    /// goes as `TerminalView::theme`; `terminals`: each terminal's own size,
    /// used by a view whose `info().terminal_sizes` is true, ignored by
    /// others).
    /// No VT parsing happens on this side: output goes to the caller's
    /// emulator as bytes. `trace`: the latency trace this is part of.
    #[uniffi::method(default(trace = None))]
    pub async fn open_view(
        &self,
        machine_id: String,
        target: ViewTarget,
        cols: u16,
        rows: u16,
        theme: Theme,
        timeout_ms: u32,
        terminals: Vec<TerminalSize>,
        trace: Option<String>,
    ) -> Result<Arc<TerminalView>, FfiError> {
        let m = self.machine_id(&machine_id)?;
        let c = self.client.clone();
        let opts = self.view_opts.clone();
        let target = match target {
            ViewTarget::Tab { tab_id } => Target::Tab(tab_id.into()),
            ViewTarget::Terminal { terminal_id } => Target::Terminal(terminal_id.into()),
        };
        let view = self
            .rt
            .run(scope(trace.map(TraceId::from), async move {
                let size = ViewSize {
                    cols,
                    rows,
                    terminals: terminal_sizes(terminals),
                };
                c.open_view_with(&m, target, size, theme.into(), ms(timeout_ms), opts)
                    .await
            }))
            .await??;
        Ok(TerminalView::new(self.rt.clone(), view))
    }

    /// The sidebar of every machine under `prefs`, from the kept catalogs
    /// (a machine whose catalog is not watched is a row only; see
    /// `sidebar_model`, which watches them all).
    pub fn sidebar(&self, prefs: crate::sidebar::SidebarPrefs) -> crate::sidebar::Sidebar {
        self.client.sidebar(&prefs.into()).into()
    }

    /// A sidebar model: each `update` returns the projection and what
    /// changed since the previous one.
    pub fn sidebar_model(&self) -> Arc<crate::sidebar::SidebarModel> {
        Arc::new(crate::sidebar::SidebarModel {
            rt: self.rt.clone(),
            client: self.client.clone(),
            last: std::sync::Mutex::new(Default::default()),
        })
    }

    /// A new stream of client-wide events (from now on).
    pub fn events(&self) -> Arc<ClientEvents> {
        Arc::new(ClientEvents {
            rt: self.rt.clone(),
            rx: tokio::sync::Mutex::new(self.client.subscribe()),
            own: Stop::default(),
            client: self.stop.clone(),
        })
    }

    /// A new stream of catalog changes (from now on).
    pub fn catalog_events(&self) -> Arc<CatalogEvents> {
        Arc::new(CatalogEvents {
            rt: self.rt.clone(),
            client: self.client.clone(),
            rx: tokio::sync::Mutex::new(self.client.subscribe()),
            own: Stop::default(),
            stop: self.stop.clone(),
        })
    }
}

impl YahuiClient {
    fn start(
        invites: Vec<yahui_client::Invite>,
        config: ClientConfig,
    ) -> Result<Arc<Self>, FfiError> {
        if invites.is_empty() {
            return Err(FfiError::invalid("no invites"));
        }
        let rt = Rt::new(config.worker_threads as usize)?;
        // Latency traces: the switch, and the cold start's trace begun
        // before anything is dialled (its connection sequence carries it).
        let tracer = yahui_client::Tracer::default();
        tracer.set_enabled(config.latency_tracing);
        let cold_start = config.cold_start_ms_ago.and_then(|ago| {
            tracer.begin(
                yahui_protocol::trace::TraceAction::AppColdStart,
                Duration::from_millis(ago),
            )
        });
        if let Some(id) = &cold_start {
            tracer.connect(id);
        }
        let opts = ClientOptions {
            connect: ConnectOptions {
                timeout: ms(config.connect_timeout_ms),
                platform: config.platform.clone(),
                tracer,
                tailnet: crate::tailnet::dialer(),
                ..ConnectOptions::default()
            },
            discovery_limit: ms(config.discovery_limit_ms),
            groups_cache: config.groups_cache_path.clone().map(std::path::PathBuf::from),
            account_usage_cache: config
                .account_usage_cache_path
                .clone()
                .map(std::path::PathBuf::from),
            kept: config.kept_path.clone().map(std::path::PathBuf::from),
            ..ClientOptions::default()
        };
        let client = {
            let _g = rt.handle().enter();
            Client::start(invites, opts)
        };
        let mut view_opts = ViewOptions {
            screens: false,
            ..ViewOptions::default()
        };
        if config.view_queue_bytes > 0 {
            view_opts.max_queued_bytes = config.view_queue_bytes as usize;
        }
        Ok(Arc::new(YahuiClient {
            rt,
            client,
            stop: Arc::new(Stop::default()),
            view_opts,
            cold_start,
        }))
    }
}

/// Client-wide events: hubs, machines, routes, discovery. Pull them with
/// `next`; the receiver is bounded (see the crate docs).
#[derive(uniffi::Object)]
pub struct ClientEvents {
    rt: Arc<Rt>,
    rx: tokio::sync::Mutex<broadcast::Receiver<Event>>,
    own: Stop,
    client: Arc<Stop>,
}

fn global(e: Event) -> Option<ClientEvent> {
    Some(match e {
        Event::HubConnected { hub } => ClientEvent::HubConnected { hub: hub as u32 },
        Event::HubDisconnected { hub, error } => ClientEvent::HubDisconnected {
            hub: hub as u32,
            error,
        },
        Event::MachinesChanged => ClientEvent::MachinesChanged,
        Event::HubAddresses { hub, addresses } => ClientEvent::HubAddresses {
            hub: hub as u32,
            addresses,
        },
        Event::HubAdded { hub } => ClientEvent::HubAdded { hub: hub as u32 },
        Event::HubRetired { hub } => ClientEvent::HubRetired { hub: hub as u32 },
        Event::RouteChanged { machine, hub } => ClientEvent::RouteChanged {
            machine_id: machine.to_string(),
            hub: hub.map(|h| h as u32),
        },
        Event::DiscoverySettled => ClientEvent::DiscoverySettled,
        Event::CommandResolved { machine, command } => ClientEvent::CommandResolved {
            machine_id: machine.to_string(),
            command: CommandRecord::from(&*command),
        },
        Event::CommandUnconfirmed {
            machine,
            id,
            reason,
        } => ClientEvent::CommandUnconfirmed {
            machine_id: machine.to_string(),
            command_id: id.to_string(),
            reason: reason.as_str().to_owned(),
        },
        Event::UsageChanged => ClientEvent::UsageChanged,
        Event::GroupsChanged { machine } => ClientEvent::GroupsChanged {
            machine_id: machine.to_string(),
        },
        Event::AccountUsageChanged => ClientEvent::AccountUsageChanged,
        _ => return None,
    })
}

#[uniffi::export]
impl ClientEvents {
    /// The next event; `None` once the stream or the client was closed.
    pub async fn next(self: Arc<Self>) -> Option<ClientEvent> {
        let rt = self.rt.clone();
        rt.run(async move {
            let mut rx = self.rx.lock().await;
            loop {
                if self.own.is_set() || self.client.is_set() {
                    return None;
                }
                tokio::select! {
                    _ = self.own.wait() => return None,
                    _ = self.client.wait() => return None,
                    r = rx.recv() => match r {
                        Ok(e) => if let Some(e) = global(e) { return Some(e) },
                        Err(broadcast::error::RecvError::Lagged(n)) => {
                            return Some(ClientEvent::Lagged { missed: n })
                        }
                        Err(broadcast::error::RecvError::Closed) => return None,
                    },
                }
            }
        })
        .await
        .ok()
        .flatten()
    }

    /// Ends the stream; a pending `next` returns `None`.
    pub fn close(&self) {
        self.own.stop();
    }
}

/// Catalog changes: "machine X is now at revision R". Pull them with
/// `next`; changes are coalesced per machine.
#[derive(uniffi::Object)]
pub struct CatalogEvents {
    rt: Arc<Rt>,
    client: Client,
    rx: tokio::sync::Mutex<broadcast::Receiver<Event>>,
    own: Stop,
    stop: Arc<Stop>,
}

enum Got {
    One(MachineId, CatalogChangeKind),
    Lagged,
}

fn catalog_event(e: Event) -> Option<Got> {
    Some(match e {
        Event::CatalogReset { machine, .. } => Got::One(machine, CatalogChangeKind::Reset),
        Event::CatalogPatched { machine, .. } => Got::One(machine, CatalogChangeKind::Patched),
        Event::CatalogResync { machine, reason } => {
            Got::One(machine, CatalogChangeKind::Resync { reason })
        }
        _ => return None,
    })
}

#[uniffi::export]
impl CatalogEvents {
    /// The next changes (at least one, every pending one coalesced per
    /// machine); `None` once the stream or the client was closed.
    pub async fn next(self: Arc<Self>) -> Option<Vec<CatalogChange>> {
        let rt = self.rt.clone();
        rt.run(async move {
            let mut rx = self.rx.lock().await;
            let mut got: Vec<Got> = Vec::new();
            while got.is_empty() {
                if self.own.is_set() || self.stop.is_set() {
                    return None;
                }
                tokio::select! {
                    _ = self.own.wait() => return None,
                    _ = self.stop.wait() => return None,
                    r = rx.recv() => match r {
                        Ok(e) => got.extend(catalog_event(e)),
                        Err(broadcast::error::RecvError::Lagged(_)) => got.push(Got::Lagged),
                        Err(broadcast::error::RecvError::Closed) => return None,
                    },
                }
            }
            loop {
                match rx.try_recv() {
                    Ok(e) => got.extend(catalog_event(e)),
                    Err(broadcast::error::TryRecvError::Lagged(_)) => got.push(Got::Lagged),
                    Err(_) => break,
                }
            }
            drop(rx);
            // Coalesce: the last kind per machine, in order of first mention.
            let mut order: Vec<MachineId> = Vec::new();
            let mut last: BTreeMap<MachineId, CatalogChangeKind> = BTreeMap::new();
            let mut put = |m: MachineId, k: CatalogChangeKind| {
                if !last.contains_key(&m) {
                    order.push(m.clone());
                }
                last.insert(m, k);
            };
            for g in got {
                match g {
                    Got::One(m, k) => put(m, k),
                    Got::Lagged => {
                        for m in self.client.machines() {
                            if self.client.catalog_shared(&m.id).is_some() {
                                put(m.id, CatalogChangeKind::Reset);
                            }
                        }
                    }
                }
            }
            Some(
                order
                    .into_iter()
                    .map(|m| {
                        let cat = self.client.catalog_shared(&m);
                        CatalogChange {
                            machine_id: m.to_string(),
                            revision: cat.as_ref().map(|c| c.state.revision().to_string()),
                            stale: cat.as_ref().is_none_or(|c| c.stale),
                            kind: last.remove(&m).expect("recorded"),
                        }
                    })
                    .collect(),
            )
        })
        .await
        .ok()
        .flatten()
    }

    /// Ends the stream; a pending `next` returns `None`.
    pub fn close(&self) {
        self.own.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A store's changed groups reach the client-wide stream (the app
    /// updates the sidebar on it).
    #[test]
    fn groups_changes_cross_the_boundary() {
        assert_eq!(
            global(Event::GroupsChanged {
                machine: MachineId::from("mach_a")
            }),
            Some(ClientEvent::GroupsChanged {
                machine_id: "mach_a".into()
            })
        );
    }

    /// A changed usage reading reaches the client-wide stream; the record
    /// keeps every window as the source gave it.
    #[test]
    fn usage_changes_and_readings_cross_the_boundary() {
        assert_eq!(global(Event::UsageChanged), Some(ClientEvent::UsageChanged));
        assert_eq!(
            global(Event::AccountUsageChanged),
            Some(ClientEvent::AccountUsageChanged)
        );
        let u = yahui_client::ProviderUsage {
            machine: MachineId::from("m_1"),
            agent: "codex".into(),
            account: Some("acct-a".into()),
            windows: vec![
                yahui_protocol::agent::RateLimitWindow {
                    window: "300m".into(),
                    group: Some("group-a".into()),
                    group_name: Some("Group A".into()),
                    used_percent: Some(86.0),
                    resets_at: Some("2030-01-01T15:00:00Z".into()),
                    period_s: Some(18_000),
                    observed_at: Some("2030-01-01T10:00:00Z".into()),
                },
                yahui_protocol::agent::RateLimitWindow {
                    window: "10080m".into(),
                    used_percent: None,
                    resets_at: None,
                    observed_at: None,
                    ..Default::default()
                },
            ],
            observed_at: Some("2030-01-01T10:00:00Z".into()),
        };
        assert_eq!(
            ProviderUsageRecord::from(&u),
            ProviderUsageRecord {
                machine_id: "m_1".into(),
                agent_kind: "codex".into(),
                account: Some("acct-a".into()),
                windows: vec![
                    RateLimitWindowRecord {
                        window: "300m".into(),
                        group: Some("group-a".into()),
                        group_name: Some("Group A".into()),
                        used_percent: Some(86.0),
                        resets_at: Some("2030-01-01T15:00:00Z".into()),
                        period_s: Some(18_000),
                        observed_at: Some("2030-01-01T10:00:00Z".into()),
                    },
                    RateLimitWindowRecord {
                        window: "10080m".into(),
                        group: None,
                        group_name: None,
                        used_percent: None,
                        resets_at: None,
                        period_s: None,
                        observed_at: None
                    },
                ],
                observed_at: Some("2030-01-01T10:00:00Z".into()),
            }
        );
    }

    /// The library's "could not confirm" end reaches the client-wide stream
    /// as its own case (the GUI frees the target and re-reads the catalog).
    #[test]
    fn an_unconfirmed_command_maps_to_its_own_event() {
        let e = global(Event::CommandUnconfirmed {
            machine: MachineId::from("m_1"),
            id: CommandId::from("c_1"),
            reason: yahui_client::Unconfirmed::SourceLost,
        });
        assert_eq!(
            e,
            Some(ClientEvent::CommandUnconfirmed {
                machine_id: "m_1".into(),
                command_id: "c_1".into(),
                reason: "source_lost".into(),
            })
        );
    }
}


/// A weak reference keeps allocation identity without keeping the old
/// catalog alive. Arc::make_mut detaches weak readers on an in-place patch.
struct CatalogStamp {
    state: std::sync::Weak<yahui_protocol::catalog::CatalogState>,
    hub: usize,
    stale: bool,
    held: bool,
}

impl CatalogStamp {
    fn changed(last: &mut Option<Self>, current: &yahui_client::SharedCatalog) -> bool {
        let state = Arc::downgrade(&current.state);
        if last.as_ref().is_some_and(|old| {
            old.state.ptr_eq(&state)
                && old.hub == current.hub
                && old.stale == current.stale
                && old.held == current.held
        }) {
            return false;
        }
        *last = Some(Self { state, hub: current.hub, stale: current.stale, held: current.held });
        true
    }
}

#[derive(uniffi::Enum)]
pub enum CatalogRead {
    Unchanged,
    Snapshot { value: Option<Catalog> },
}

#[derive(uniffi::Object)]
pub struct CatalogReader {
    client: Client,
    machine: MachineId,
    last: std::sync::Mutex<Option<CatalogStamp>>,
}

#[uniffi::export]
impl CatalogReader {
    pub fn read(&self) -> CatalogRead {
        let mut last = self.last.lock().unwrap();
        let Some(current) = self.client.catalog_shared(&self.machine) else {
            *last = None;
            return CatalogRead::Snapshot { value: None };
        };
        if !CatalogStamp::changed(&mut last, &current) {
            return CatalogRead::Unchanged;
        }
        CatalogRead::Snapshot {
            value: Some(Catalog::of(&current.state, current.hub, current.stale)),
        }
    }
}

#[test]
fn catalog_reader_detects_patches_resync_and_route_changes() {
    use yahui_protocol::catalog::CatalogState;
    let snap = serde_json::json!({"machine_id": "machine-a", "revision": "1",
        "runtimes": [], "workspaces": [], "tabs": [], "panes": [], "terminals": []});
    let mut current = yahui_client::SharedCatalog {
        state: Arc::new(CatalogState::from_snapshot(serde_json::from_value(snap).unwrap()).unwrap()),
        hub: 0,
        stale: false,
        held: false,
    };
    let mut last = None;
    assert!(CatalogStamp::changed(&mut last, &current));
    assert!(!CatalogStamp::changed(&mut last, &current));
    current.stale = true;
    assert!(CatalogStamp::changed(&mut last, &current));
    current.hub = 1;
    assert!(CatalogStamp::changed(&mut last, &current));
    assert_eq!(Arc::strong_count(&current.state), 1);
    let _ = Arc::make_mut(&mut current.state);
    assert!(CatalogStamp::changed(&mut last, &current));
    assert!(!CatalogStamp::changed(&mut last, &current));
}
