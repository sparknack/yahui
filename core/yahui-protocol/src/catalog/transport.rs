//! Catalog transport: `catalog.get`, `catalog.watch`, snapshots, `catalog.patch`
//! and the `watch.event` envelope (architecture §6.1–6.3).

use super::model::{Pane, Runtime, Tab, Terminal, Workspace};
use crate::ids::{MachineId, Revision, Seq, WatchId};
use crate::macros::open_enum;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Complete catalog of one machine. Collections absent on the wire decode as empty.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CatalogSnapshot {
    pub machine_id: MachineId,
    pub revision: Revision,
    /// Home directory of the user the source runs as (absolute path, as the
    /// source's backends see it). Machine-level and fixed for one source
    /// process: patches never change it. Absent from older sources.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home: Option<String>,
    #[serde(default)]
    pub runtimes: Vec<Runtime>,
    #[serde(default)]
    pub workspaces: Vec<Workspace>,
    #[serde(default)]
    pub tabs: Vec<Tab>,
    #[serde(default)]
    pub panes: Vec<Pane>,
    #[serde(default)]
    pub terminals: Vec<Terminal>,
}

/// `catalog.get` / `catalog.watch` params.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogParams {
    pub machine_id: MachineId,
}

/// `catalog.get` result: a one-time snapshot, not to be joined with a later watch.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CatalogGetResult {
    pub cache_epoch: String,
    pub snapshot: CatalogSnapshot,
}

/// `catalog.watch` result: atomic initial snapshot at `seq = "0"`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CatalogWatchResult {
    pub watch_id: WatchId,
    pub cache_epoch: String,
    pub seq: Seq,
    pub snapshot: CatalogSnapshot,
}

/// `watch.close` params.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchCloseParams {
    pub watch_id: WatchId,
}

/// `watch.close` result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchCloseResult {
    pub closed: bool,
}

/// Changed entities of a patch; each one a complete replacement object.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CatalogUpserts {
    #[serde(default)]
    pub runtimes: Vec<Runtime>,
    #[serde(default)]
    pub workspaces: Vec<Workspace>,
    #[serde(default)]
    pub tabs: Vec<Tab>,
    #[serde(default)]
    pub panes: Vec<Pane>,
    #[serde(default)]
    pub terminals: Vec<Terminal>,
}

impl CatalogUpserts {
    pub fn is_empty(&self) -> bool {
        self.runtimes.is_empty()
            && self.workspaces.is_empty()
            && self.tabs.is_empty()
            && self.panes.is_empty()
            && self.terminals.is_empty()
    }
}

open_enum! {
    /// Entity kind of a delete. An unknown kind refers to nothing this version holds.
    pub enum EntityKind {
        Runtime => "runtime",
        Workspace => "workspace",
        Tab => "tab",
        Pane => "pane",
        Terminal => "terminal",
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogDelete {
    pub entity: EntityKind,
    pub id: String,
}

/// `catalog.patch` data.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CatalogPatch {
    pub machine_id: MachineId,
    pub base_revision: Revision,
    pub revision: Revision,
    #[serde(default)]
    pub upserts: CatalogUpserts,
    #[serde(default)]
    pub deletes: Vec<CatalogDelete>,
}

/// `watch.closed` data.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchClosed {
    /// e.g. `resync_required`, `resource_limit`.
    pub reason: String,
}

/// The `watch.event` notification params (§6.1). `data` depends on `type`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WatchEvent<D = Value> {
    pub watch_id: WatchId,
    pub cache_epoch: String,
    /// `"0"` is the initial snapshot; notifications strictly increase.
    pub seq: Seq,
    pub r#type: String,
    pub data: D,
}

/// Watch event types.
pub mod event_type {
    pub const CATALOG_PATCH: &str = "catalog.patch";
    pub const MACHINES_CHANGED: &str = "machines.changed";
    pub const WATCH_CLOSED: &str = "watch.closed";
}

/// Typed `watch.event` data. Unknown types keep their raw data and are ignored by receivers.
#[derive(Debug, Clone, PartialEq)]
pub enum WatchEventData {
    CatalogPatch(CatalogPatch),
    MachinesChanged(crate::hub::MachineList),
    WatchClosed(WatchClosed),
    Unknown { r#type: String, data: Value },
}

impl WatchEvent<Value> {
    /// Decodes `data` according to `type`. Known types with malformed data are errors.
    pub fn typed(&self) -> Result<WatchEventData, serde_json::Error> {
        Ok(match self.r#type.as_str() {
            event_type::CATALOG_PATCH => {
                WatchEventData::CatalogPatch(CatalogPatch::deserialize(&self.data)?)
            }
            event_type::MACHINES_CHANGED => {
                WatchEventData::MachinesChanged(crate::hub::MachineList::deserialize(&self.data)?)
            }
            event_type::WATCH_CLOSED => {
                WatchEventData::WatchClosed(WatchClosed::deserialize(&self.data)?)
            }
            other => WatchEventData::Unknown {
                r#type: other.to_owned(),
                data: self.data.clone(),
            },
        })
    }
}

impl WatchEventData {
    pub fn type_name(&self) -> &str {
        match self {
            WatchEventData::CatalogPatch(_) => event_type::CATALOG_PATCH,
            WatchEventData::MachinesChanged(_) => event_type::MACHINES_CHANGED,
            WatchEventData::WatchClosed(_) => event_type::WATCH_CLOSED,
            WatchEventData::Unknown { r#type, .. } => r#type,
        }
    }

    pub fn to_data(&self) -> Value {
        match self {
            WatchEventData::CatalogPatch(p) => serde_json::to_value(p),
            WatchEventData::MachinesChanged(m) => serde_json::to_value(m),
            WatchEventData::WatchClosed(c) => serde_json::to_value(c),
            WatchEventData::Unknown { data, .. } => Ok(data.clone()),
        }
        .expect("protocol types serialize")
    }

    /// Builds the envelope.
    pub fn into_event(self, watch_id: WatchId, cache_epoch: String, seq: Seq) -> WatchEvent {
        WatchEvent {
            watch_id,
            cache_epoch,
            seq,
            r#type: self.type_name().to_owned(),
            data: self.to_data(),
        }
    }
}
