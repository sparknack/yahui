//! `yahui-client` for Swift, through [UniFFI](https://mozilla.github.io/uniffi-rs)
//! (proc-macro mode). The Apple client is a native SwiftUI shell over this
//! library: Swift does not implement the protocol (docs/00-design-decisions.md,
//! 实现). Generated bindings: `apple/scripts/gen-bindings.sh` →
//! `apple/Packages/YahuiKit`.
//!
//! # Surface
//!
//! - Pairing: [`parse_pairing_text`], [`pair_device`] (the credential to
//!   keep in the Keychain); [`YahuiClient::network_changed`],
//!   [`YahuiClient::hub_invite`] and `ClientEvent::HubAddresses` keep it fresh.
//! - [`YahuiClient`]: one client over a set of invites. Lifecycle
//!   (`new` / `from_invites`, `shutdown`, `discovery_settled`,
//!   `wait_discovery`), machines (`machines`, `machine`, `resolve_machine`,
//!   `hubs`), catalogs (`watch_catalog`, `unwatch_catalog`, `catalog`),
//!   commands (`submit`, `command_get`, `worktrees`), terminal views
//!   (`open_view`) and the two client-wide event channels (`events`,
//!   `catalog_events`).
//! - [`TerminalView`]: one open view: `info`, `next_events`
//!   (`next_events_timeout`, `queued_output_bytes`), ordered non-blocking
//!   input (`enqueue_key`, `enqueue_text`, `enqueue_paste`, `enqueue_mouse`,
//!   `enqueue_semantic`, `enqueue_bytes`, `enqueue_automatic`,
//!   `enqueue_focus`, `enqueue_resize`), the same awaited (`key`, `text`,
//!   `paste`, `mouse`, `semantic`, `bytes`, `automatic`, `focus`, `resize`,
//!   `theme`), `read_selection` (a selection's text as the terminal holds
//!   it, wrapped lines joined) and `close`.
//! - Sidebar: [`YahuiClient::sidebar`] and [`SidebarModel`] (the projection
//!   of `yahui_client::sidebar`, plus what changed since the last update).
//! - Search: [`YahuiClient::search`] (`yahui_client::search`: one search
//!   over everything, hits drawn as their paths).
//! - [`ClientEvents`] / [`CatalogEvents`]: pull-based event streams.
//! - Agent conversations: `Terminal.chat_binding`,
//!   [`YahuiClient::watch_conversation`] and [`ConversationWatch`] (`state`,
//!   `next`, `header`, `item_changes`, `item_stamps`, `items`, `load_earlier`, `load_items`, `read_content`,
//!   `read_content_range`, `close`); items cross as JSON.
//!   [`YahuiClient::set_visible_conversations`]: what is on screen, for the
//!   order in which watches ask for their snapshots.
//! - Files (read-only, docs/01-overview/01.04-files.md): `files_list`,
//!   `files_stat`, `files_resolve`, `files_read` (one chunk),
//!   [`YahuiClient::files_stream`] ([`FileStream`]: a byte range of an
//!   audio or video file for the system player),
//!   [`YahuiClient::watch_file`] ([`FileWatch`]: change notices) and
//!   [`YahuiClient::file_tree`] ([`FileTree`]: a tree cache per root).
//! - Git changes (read-only, docs/01-overview/01.05-changes.md):
//!   `git_status`, `git_diff`, `files_read_version`, `git_read_side`,
//!   [`YahuiClient::watch_git`] ([`GitWatch`]) and [`YahuiClient::changes`]
//!   ([`Changes`]: the Changes cache per workspace).
//! - Port forwarding (docs/01-overview/01.06-forwarding.md):
//!   [`YahuiClient::open_link`] (what to open for a link in a message),
//!   `forward_open`, `forward_list`, `forward_stop`,
//!   [`YahuiClient::forward_events`] ([`ForwardFeed`]) and the pure
//!   helpers [`link_plan`] / [`link_rewrite`].
//! - Workspace Groups (docs/01-overview/01.08-workspace-groups.md): the
//!   sidebar's `groups` and `group_home` ([`SidebarModel`] watches them),
//!   `ClientEvent::GroupsChanged`, the writes `groups_create`,
//!   `groups_rename`, `groups_delete`, `groups_add_member`,
//!   `groups_remove_members` ([`GroupsWriteError`]) and the cache file
//!   (`ClientConfig.groups_cache_path`).
//! - Account usage (protocol/account-usage.md): `watch_account_usage`,
//!   `account_usage()` ([`AccountUsageRecord`]: per agent its assignment
//!   and the assigned machine's reading, per machine its tokscale),
//!   `ClientEvent::AccountUsageChanged`, the writes `account_usage_assign`,
//!   `account_usage_set_tool_version`, `account_usage_check`
//!   ([`AccountUsageWriteError`]) and the cache file
//!   (`ClientConfig.account_usage_cache_path`).
//! - Network Debug: [`YahuiClient::network_debug`] and [`NetworkDebugFeed`]
//!   (`next`, `reset`, `close`); reports cross as JSON.
//! - The device's own Tailscale node (docs/02-gateway/02.09, feature
//!   `tailnet`): `tailnet_available`, `tailnet_start`, `tailnet_stop`,
//!   `tailnet_status`, `tailnet_next_status` ([`TailnetStatus`]),
//!   `tailnet_login`, `tailnet_logout`, `tailnet_wake`; the calls that can
//!   block (`start`, `next_status`, `login`, `logout`) are async and run
//!   on a thread of their own. Every client and pairing dials a hub's
//!   tailnet addresses through it as well while it runs; such a link's
//!   route word (`HubStatus.route`) is `tailnet`.
//! - Latency traces (protocol/latency-traces.md): the switch
//!   (`set_latency_tracing`, `ClientConfig.latency_tracing`), the device
//!   (`set_trace_device`), `trace_begin`, `trace_event`, `trace_end`,
//!   `trace_connect`, `cold_start_trace`, and the optional `trace` argument
//!   of the calls an action makes. Records go to the hub by themselves.
//! - Records and enums in [`records`]: plain values (ids are strings; open
//!   vocabularies have an `Unknown(String)` case); errors are [`FfiError`].
//!
//! # Threads and runtime
//!
//! Every object owns (a share of) one tokio runtime created by
//! [`YahuiClient`]; there is no global state. Async methods run their work
//! on that runtime and await its `JoinHandle`, so the foreign executor
//! (Swift's cooperative pool) only polls a handle and never needs a tokio
//! context. Every exported object is `Send + Sync` and may be used from any
//! Swift thread or actor. The runtime is shut down in the background when
//! the last object holding it is released.
//!
//! # Events and back-pressure
//!
//! Events cross the boundary by **pull**, never by push: Swift calls an
//! `async` `next…` method, which waits until something is there and then
//! returns everything pending as one batch. Nothing is buffered in this
//! layer, so the bounds of the queues below are the only bounds:
//!
//! - **Per view** ([`TerminalView::next_events`]): events wait in the view's
//!   own queue in `yahui-client` (the protocol's slow-consumer rule: a `full`
//!   frame replaces the untaken output of its terminal back to the nearest
//!   ordered event; untaken output is bounded, default 64 MiB,
//!   [`ClientConfig::view_queue_bytes`]). If Swift does not call
//!   `next_events` in time, rendered views lose only superseded frames; a
//!   stream view that passes the bound drops its untaken output and is
//!   reopened by the library once Swift takes its events (`Reset { reopened:
//!   true }` and a fresh `Full` frame: a repaint, never a `Closed`). A view
//!   also reopens itself after a route move or a lost hub; it ends only for
//!   a final reason. Upstream of that queue the hub applies the
//!   same rules per connection, so a slow Swift consumer never slows other
//!   views, the catalog or other clients. Output bytes cross as `Vec<u8>`
//!   (Swift `Data`): one copy at the boundary, no base64, no JSON.
//! - **Client-wide** ([`ClientEvents`], [`CatalogEvents`]): each stream is a
//!   receiver on the client's bounded broadcast channel (4096 events). A
//!   receiver that falls behind loses the oldest events and gets a `Lagged`
//!   event (global) or a change for every kept catalog (catalog channel);
//!   since events only say *what changed* and the state is read with
//!   `machines()` / `catalog()`, re-reading is always enough. Catalog changes
//!   are coalesced per machine.
//!
//! Swift task cancellation does not reach a pending Rust call (UniFFI's
//! Swift futures are not cancellable): to stop waiting, call `close()` on the
//! stream (or close the view); the pending `next…` then returns `nil`.

pub mod account_usage;
pub mod agent;
pub mod attachment;
mod client;
mod error;
pub mod files;
pub mod forward;
pub mod git;
pub mod groups;
mod network;
mod resources;
pub mod records;
mod rt;
pub mod search;
pub mod sidebar;
mod tailnet;
mod trace;
mod view;
#[cfg(test)]
mod perf;

pub use account_usage::{
    AccountUsageWriteError, AccountUsageRecord, AgentAccountUsageRecord, AgentUsageReadingRecord,
    MachineUsageRecord, UsageAccountRecord, UsageAssignmentRecord, UsageToolRecord,
};
pub use agent::{
    ChatBindingRecord, ContentChunk, ConversationEvent, ConversationHeader, ConversationItem,
    ConversationRecord, ConversationRef, ConversationWatch, ItemStamp,
};
pub use attachment::{
    AttachmentHandle, AttachmentPolicyRecord, AttachmentProgressRecord, AttachmentRecord,
    AttachmentStateRecord,
};
pub use client::{CatalogEvents, ClientEvents, YahuiClient};
pub use error::{FfiError, NotReadyReason};
pub use files::{
    DirListingRecord, DirRecord, FileChunkRecord, FileEntryRecord, FileRootRecord, FileScopeRecord,
    FileStatRecord, FileStatResultRecord, FileStream, FileTree, FileTreeEventRecord, FileWatch,
    FileWatchEventRecord, ResolvedLinkRecord,
};
pub use git::{
    BranchBaseRecord, ChangeCountsRecord, ChangedFileRecord, Changes, ChangesEventRecord,
    FileDiffRecord, FileLoadRecord, FileVersionRecord, GitPatchRecord, GitSideRecord,
    GitStatusRecord, GitWatch, GitWatchEventRecord, RepoStateRecord, SideContentRecord,
    SideStateRecord,
};
pub use forward::{
    link_plan, link_rewrite, ForwardEventRecord, ForwardFeed, ForwardRecord, ForwardStateRecord,
    LinkOpenRecord, LinkPlanRecord,
};
pub use groups::{GroupMemberRecord, GroupsWriteError};
pub use network::NetworkDebugFeed;
pub use records::*;
pub use search::{SearchExtra, SearchHit, SearchKind, SearchMark, SearchRange, SearchSegment, SearchTarget};
pub use sidebar::{
    Sidebar, SidebarAction, SidebarChanges, SidebarCounts, SidebarGroup, SidebarKind, SidebarModel,
    SidebarNode, SidebarPrefs, SidebarStatus, SidebarUpdate,
};
pub use tailnet::{
    tailnet_available, tailnet_login, tailnet_logout, tailnet_next_status, tailnet_start,
    tailnet_status, tailnet_stop, tailnet_wake, TailnetStatus,
};
pub use view::TerminalView;

uniffi::setup_scaffolding!();

/// Reads a pairing text (the QR code's content, or pasted) without dialling.
#[uniffi::export]
pub fn parse_pairing_text(text: String) -> Result<PairingPreview, PairingError> {
    let p = yahui_protocol::pairing::PairingPayload::decode(&text).map_err(|e| {
        PairingError::NotPairing {
            message: e.to_string(),
        }
    })?;
    Ok(PairingPreview {
        gateway_id: p.gateway_id,
        hub_name: p.hub_name,
        addresses: p.addresses,
        expires_at_unix: p.expires_at_unix,
        relay_url: p.relay_url,
    })
}

/// A pairing the phone can watch while it runs (docs 02.08 "Pairing
/// through the relay"): [`PairingAttempt::pair`] does what [`pair_device`]
/// does; meanwhile [`PairingAttempt::waiting_for_approval`] turns true once
/// the claim reached the Mac through the relay and waits until the owner
/// approves it there ("Waiting for approval on your Mac"), at most
/// [`PairingAttempt::approval_timeout_secs`].
#[derive(uniffi::Object, Default)]
pub struct PairingAttempt {
    waiting: std::sync::atomic::AtomicBool,
    timeout_secs: std::sync::atomic::AtomicU64,
}

#[uniffi::export]
impl PairingAttempt {
    #[uniffi::constructor]
    pub fn new() -> std::sync::Arc<Self> {
        std::sync::Arc::new(Self::default())
    }

    /// Whether the Mac's owner is being asked to approve this device.
    pub fn waiting_for_approval(&self) -> bool {
        self.waiting.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// How long the owner has to answer on the Mac (0 until asked).
    pub fn approval_timeout_secs(&self) -> u64 {
        self.timeout_secs.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// [`pair_device`], updating this attempt's state while it runs.
    pub async fn pair(
        self: std::sync::Arc<Self>,
        text: String,
        name: String,
        kind: String,
        config: ClientConfig,
    ) -> Result<Invite, PairingError> {
        let rt = rt::Rt::new(1).map_err(|e| PairingError::Other {
            message: e.to_string(),
        })?;
        let opts = pairing_options(&config);
        let me = self.clone();
        let r = rt
            .run(async move {
                yahui_client::pair_observed(&text, &name, &kind, &opts, move |p| match p {
                    yahui_client::PairProgress::WaitingForApproval { timeout_secs } => {
                        me.timeout_secs
                            .store(timeout_secs, std::sync::atomic::Ordering::SeqCst);
                        me.waiting.store(true, std::sync::atomic::Ordering::SeqCst);
                    }
                })
                .await
            })
            .await
            .map_err(|e| PairingError::Other {
                message: e.to_string(),
            })?;
        self.waiting
            .store(false, std::sync::atomic::Ordering::SeqCst);
        r.map(Invite::from).map_err(PairingError::from)
    }
}

/// How a pairing dials: the client's per-address timeout and platform,
/// and the device's tailnet node when this build has one.
fn pairing_options(config: &ClientConfig) -> yahui_client::ConnectOptions {
    yahui_client::ConnectOptions {
        timeout: std::time::Duration::from_millis(u64::from(config.connect_timeout_ms.max(1))),
        platform: config.platform.clone(),
        tailnet: tailnet::dialer(),
        ..yahui_client::ConnectOptions::default()
    }
}

/// Pairs this device with the hub of a pairing text: makes a new key
/// pair, proves the one-time code to the hub over TLS pinned to the code's
/// fingerprint, and returns the credential to keep in the Keychain.
/// `name` is how the owner will see this device; `kind` what it is
/// (`iPhone`, `iPad`).
#[uniffi::export]
pub async fn pair_device(
    text: String,
    name: String,
    kind: String,
    config: ClientConfig,
) -> Result<Invite, PairingError> {
    let rt = rt::Rt::new(1).map_err(|e| PairingError::Other {
        message: e.to_string(),
    })?;
    let opts = pairing_options(&config);
    let r = rt
        .run(async move { yahui_client::pair(&text, &name, &kind, &opts).await })
        .await
        .map_err(|e| PairingError::Other {
            message: e.to_string(),
        })?;
    r.map(Invite::from).map_err(PairingError::from)
}

/// Parses credential text (a JSON array, or one JSON object per line), as
/// the app keeps it in the Keychain.
#[uniffi::export]
pub fn parse_invites(text: String) -> Result<Vec<Invite>, FfiError> {
    yahui_client::parse_invites(&text)
        .map(|v| v.into_iter().map(Invite::from).collect())
        .map_err(|message| FfiError::InvalidInput { message })
}

/// The default [`ClientConfig`].
#[uniffi::export]
pub fn default_client_config() -> ClientConfig {
    ClientConfig::default()
}

/// Keeps in the kept-state file at `path` (`ClientConfig::kept_path`) only
/// what the hubs `gateway_ids` listed: an unpair, also while no client runs
/// (the last hub). A missing file stays missing; a failed write is logged.
#[uniffi::export]
pub fn kept_retain_hubs(path: String, gateway_ids: Vec<String>) {
    if let Err(e) = yahui_client::kept::retain_hubs(std::path::Path::new(&path), &gateway_ids) {
        tracing::warn!(error = %e, "kept state not pruned");
    }
}
