//! Method names and typed request/notification dispatch.

use crate::catalog::{CatalogParams, WatchCloseParams, WatchEvent};
use crate::command::{Command, CommandGetParams, CommandSubmitParams, WorktreeListParams};
use crate::hub::MachinesWatchParams;
use crate::ids::{MachineId, Revision};
use crate::jsonrpc::{Notification, Request};
use crate::terminal::{
    TerminalViewCloseParams, TerminalViewEventParams, TerminalViewOpenParams,
    TerminalViewReadSelectionParams, TerminalViewSendParams,
};
use crate::version::HelloParams;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const SESSION_HELLO: &str = "session.hello";
pub const MACHINES_WATCH: &str = "machines.watch";
pub const CATALOG_GET: &str = "catalog.get";
pub const CATALOG_WATCH: &str = "catalog.watch";
pub const WATCH_CLOSE: &str = "watch.close";
pub const COMMAND_SUBMIT: &str = "command.submit";
pub const COMMAND_GET: &str = "command.get";
pub const COMMAND_RESOLVE: &str = "command.resolve";
pub const WORKTREE_LIST: &str = "worktree.list";
/// This device shows a workspace now: `{machine_id, runtime_id,
/// workspace_id}` → `{}` ([`crate::command::WorkspaceShownParams`]). The
/// source keeps the time as the workspace's `shown_at`; read permission
/// suffices, as for watching the catalog. Every runtime of a source that
/// takes it lists it in its capabilities.
pub const WORKSPACE_SHOWN: &str = "workspace.shown";
/// A round trip to a machine's source, routed by `machine_id` like any
/// machine request: `{machine_id}` → `{}` (the network debug capsule's
/// probe; a source before it answers "method not found", which measures the
/// same round trip). Read permission suffices; counted as `debug` traffic.
pub const SOURCE_PING: &str = "source.ping";
pub const TERMINAL_VIEW_OPEN: &str = "terminal.view.open";
pub const TERMINAL_VIEW_SEND: &str = "terminal.view.send";
pub const TERMINAL_VIEW_CLOSE: &str = "terminal.view.close";
/// The text between two cells of a view's terminal, soft wraps joined
/// (optional; [`crate::terminal::TerminalViewReadSelectionParams`]).
pub const TERMINAL_VIEW_READ_SELECTION: &str = "terminal.view.read_selection";

pub const WATCH_EVENT: &str = "watch.event";
pub const TERMINAL_VIEW_EVENT: &str = "terminal.view.event";
pub const COMMAND_UPDATED: &str = "command.updated";
pub const GATEWAY_ENDPOINTS_CHANGED: &str = "gateway.endpoints_changed";

/// Requests this crate types. Anything else is `Other` (a hub forwards it or
/// answers method-not-found; it is not an error to decode).
#[derive(Debug, Clone, PartialEq)]
pub enum KnownRequest {
    SessionHello(HelloParams),
    MachinesWatch(MachinesWatchParams),
    CatalogGet(CatalogParams),
    CatalogWatch(CatalogParams),
    WatchClose(WatchCloseParams),
    CommandSubmit(Box<CommandSubmitParams>),
    CommandGet(CommandGetParams),
    WorktreeList(WorktreeListParams),
    TerminalViewOpen(TerminalViewOpenParams),
    TerminalViewSend(TerminalViewSendParams),
    TerminalViewClose(TerminalViewCloseParams),
    TerminalViewReadSelection(TerminalViewReadSelectionParams),
    Other { method: String, params: Value },
}

impl KnownRequest {
    /// Decodes params by method. Known methods with malformed params are errors.
    pub fn parse(req: &Request) -> Result<Self, serde_json::Error> {
        let p = &req.params;
        Ok(match req.method.as_str() {
            SESSION_HELLO => KnownRequest::SessionHello(HelloParams::deserialize(p)?),
            MACHINES_WATCH => KnownRequest::MachinesWatch(MachinesWatchParams::deserialize(p)?),
            CATALOG_GET => KnownRequest::CatalogGet(CatalogParams::deserialize(p)?),
            CATALOG_WATCH => KnownRequest::CatalogWatch(CatalogParams::deserialize(p)?),
            WATCH_CLOSE => KnownRequest::WatchClose(WatchCloseParams::deserialize(p)?),
            COMMAND_SUBMIT => {
                KnownRequest::CommandSubmit(Box::new(CommandSubmitParams::deserialize(p)?))
            }
            COMMAND_GET => KnownRequest::CommandGet(CommandGetParams::deserialize(p)?),
            WORKTREE_LIST => KnownRequest::WorktreeList(WorktreeListParams::deserialize(p)?),
            TERMINAL_VIEW_OPEN => {
                KnownRequest::TerminalViewOpen(TerminalViewOpenParams::deserialize(p)?)
            }
            TERMINAL_VIEW_SEND => {
                KnownRequest::TerminalViewSend(TerminalViewSendParams::deserialize(p)?)
            }
            TERMINAL_VIEW_CLOSE => {
                KnownRequest::TerminalViewClose(TerminalViewCloseParams::deserialize(p)?)
            }
            TERMINAL_VIEW_READ_SELECTION => KnownRequest::TerminalViewReadSelection(
                TerminalViewReadSelectionParams::deserialize(p)?,
            ),
            other => KnownRequest::Other {
                method: other.to_owned(),
                params: p.clone(),
            },
        })
    }

    /// The machine a hub routes this request to, when the params name one.
    /// `terminal.view.send/close/read_selection` and `watch.close` are routed by the view or
    /// watch the hub recorded when it was opened.
    pub fn machine_id(&self) -> Option<&MachineId> {
        match self {
            KnownRequest::CatalogGet(p) | KnownRequest::CatalogWatch(p) => Some(&p.machine_id),
            KnownRequest::CommandSubmit(p) => Some(&p.machine_id),
            KnownRequest::CommandGet(p) => Some(&p.machine_id),
            KnownRequest::WorktreeList(p) => Some(&p.machine_id),
            KnownRequest::TerminalViewOpen(p) => Some(&p.machine_id),
            _ => None,
        }
    }
}

/// `gateway.endpoints_changed` params.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EndpointsChanged {
    pub endpoints_revision: Revision,
}

/// Server-to-client notifications. Unknown methods are kept raw and ignored (architecture §5.6).
#[derive(Debug, Clone, PartialEq)]
pub enum ServerNotification {
    WatchEvent(WatchEvent),
    TerminalViewEvent(TerminalViewEventParams),
    CommandUpdated(Box<Command>),
    EndpointsChanged(EndpointsChanged),
    Unknown { method: String, params: Value },
}

impl ServerNotification {
    pub fn parse(n: &Notification) -> Result<Self, serde_json::Error> {
        let p = &n.params;
        Ok(match n.method.as_str() {
            WATCH_EVENT => ServerNotification::WatchEvent(WatchEvent::deserialize(p)?),
            TERMINAL_VIEW_EVENT => {
                ServerNotification::TerminalViewEvent(TerminalViewEventParams::deserialize(p)?)
            }
            COMMAND_UPDATED => {
                ServerNotification::CommandUpdated(Box::new(Command::deserialize(p)?))
            }
            GATEWAY_ENDPOINTS_CHANGED => {
                ServerNotification::EndpointsChanged(EndpointsChanged::deserialize(p)?)
            }
            other => ServerNotification::Unknown {
                method: other.to_owned(),
                params: p.clone(),
            },
        })
    }

    pub fn to_notification(&self) -> Notification {
        let (method, params) = match self {
            ServerNotification::WatchEvent(e) => (WATCH_EVENT, serde_json::to_value(e)),
            ServerNotification::TerminalViewEvent(e) => {
                (TERMINAL_VIEW_EVENT, serde_json::to_value(e))
            }
            ServerNotification::CommandUpdated(c) => (COMMAND_UPDATED, serde_json::to_value(c)),
            ServerNotification::EndpointsChanged(e) => {
                (GATEWAY_ENDPOINTS_CHANGED, serde_json::to_value(e))
            }
            ServerNotification::Unknown { method, params } => {
                return Notification::new(method.clone(), params.clone());
            }
        };
        Notification::new(method, params.expect("protocol types serialize"))
    }
}
