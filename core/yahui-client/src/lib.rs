//! A reference Yahui client that speaks only Yahui's protocols to hubs.
//!
//! - [`invite`]: what pairing with one hub yields (addresses, pinned
//!   certificate fingerprint, device id and this device's key);
//!   [`pair`] does the pairing, [`device`] holds the key pair and TLS.
//! - [`conn`]: one TLS connection to one hub: hello, requests, notifications.
//! - [`tailnet`]: the device's own tailnet node as a transport: the
//!   `tailnet:` form of a hub's tailnet addresses, dialled through it.
//! - [`agent`]: watched agent conversations (reducer state, history, content).
//! - [`attachment`]: files and pasted images for a prompt (same-machine
//!   references, resumable uploads over stream frames).
//! - [`files`]: read-only file browsing: one-shot calls, change notices and
//!   a tree cache per root.
//! - [`media`]: byte ranges of audio and video files for the system player
//!   (`files.stream` over stream frames, resumed after a cut).
//! - [`git`]: read-only Git changes: status, patches, both sides of a file,
//!   change notices and the Changes cache per workspace.
//! - [`forward`]: port forwards for `localhost` links (local listeners,
//!   streams over the machine's route) and the link rewriting helper.
//! - [`client`]: several hubs at once: machines merged by `machine_id`, route
//!   selection per machine, kept catalogs, commands that survive a hub loss.
//! - [`groups`]: Workspace Groups: the kept snapshot of every store, its
//!   cache file, the writes' params.
//! - [`terminal`]: terminal views over a machine's selected route.
//! - [`usage`]: account usage: the newest rate-limit reading of each provider
//!   from every watched conversation.
//! - [`account_usage`]: the agents' subscription quota read by tokscale on
//!   one chosen machine per agent: every machine's state, the newest
//!   settings, the projection per agent.
//! - [`network`]: Network Debug: this client's counters per hub merged with
//!   each hub's `network.watch` updates.
//! - [`recent`]: Recent: the workspaces shown in the last 24 hours on any
//!   device (each machine's times and this device's visits), and the send of
//!   `workspace.shown`.
//! - [`search`]: one search over everything the client knows (projects,
//!   machines, groups, workspaces, tabs, panes, terminals, agents): ranked
//!   hits, each drawn as its path.
//! - [`runtime`]: which runtime a command or a runtime spec means.
//! - [`screen`]: a per-terminal screen on a VT parser, and stream-mode input
//!   encoding.
//! - [`trace`]: latency traces of user actions (the Latency debug switch):
//!   the trace id on the action's requests, what came back, the records sent
//!   to the hub.

pub mod account_usage;
pub mod agent;
pub mod attachment;
pub mod client;
pub mod conn;
pub mod device;
pub mod files;
pub mod forward;
pub mod git;
pub mod groups;
pub mod invite;
pub mod kept;
pub mod media;
pub mod network;
pub mod pair;
pub mod paths;
pub mod recent;
pub mod route;
pub mod runtime;
pub mod screen;
pub mod search;
pub mod sidebar;
pub mod tailnet;
pub mod terminal;
pub mod trace;
pub mod usage;
pub mod wire;
pub mod probe;

pub use agent::{AgentError, AgentWatch, AgentWatchEvent, ContentRange, ItemLog, ItemsQuery, SendError, Sent, TakenBack, WatchChanges, WatchOptions};
pub use attachment::{
    AttachError, Attachment, AttachmentProgress, AttachmentSource, AttachmentState,
};
pub use client::{
    new_command_id, CatalogView, Client, SharedCatalog, ClientOptions, Event, MachineView, RouteView, SubmitError,
    SubmitOutcome, Unconfirmed, UnresolvedView, FOLLOW_LIMIT, FOLLOW_MISSES, FOLLOW_STEPS,
};
pub use conn::{CallError, ConnectError, ConnectOptions, Connection};
pub use device::DeviceKey;
pub use files::{DirNode, FileTree, FileWatch, FileWatchEvent, FilesError, TreeEvent};
pub use forward::{
    plan_link, ForwardError, ForwardEvent, ForwardFailure, ForwardInfo, ForwardState, LinkOpen,
    LinkPlan, LocalLink,
};
pub use groups::{GroupStore, GroupsBook, StoreState};
pub use git::{
    Changes, ChangesEvent, FileDiff, FileLoad, GitWatch, GitWatchEvent, SideContent, SideState,
};
pub use invite::{load_invites, parse_invites, Invite};
pub use media::FileStream;
pub use paths::{path_candidates, PathCandidate, PathContext};
pub use pair::{
    pair, pair_observed, pair_with_key, pair_with_key_observed, PairError, PairProgress,
    NOT_DIRECT, NOT_REACHABLE,
};
pub use screen::{Key, Screen};
pub use terminal::{
    FrameFacts, NotReady, RecoveryOptions, RecoveryStats, SelectionRead, Target, View, ViewError,
    ViewEvent, ViewEvents, ViewInputs, ViewOptions, ViewSize,
};
pub use trace::Tracer;
pub use usage::ProviderUsage;
