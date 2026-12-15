//! A pure, validated catalog for one machine (architecture §6.2).
//!
//! Snapshots replace the authoritative sets. Patches are checked against the
//! current revision, applied to a candidate, validated, and only then
//! published; any failure keeps the last-good state and tells the caller to
//! resync (re-watch).

use super::model::{Pane, PaneContent, PaneLayout, Runtime, Tab, Terminal, Workspace};
use super::transport::{CatalogPatch, CatalogSnapshot, EntityKind};
use crate::ids::{MachineId, PaneId, Revision, RuntimeId, TabId, TerminalId, WorkspaceId};
use std::collections::{BTreeMap, BTreeSet};

/// A violated referential or structural rule.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum IntegrityError {
    #[error("duplicate {entity} id {id}")]
    DuplicateId { entity: &'static str, id: String },
    #[error("runtime {runtime} belongs to machine {machine}, not this catalog's")]
    RuntimeMachine {
        runtime: RuntimeId,
        machine: MachineId,
    },
    #[error("workspace {workspace} references missing runtime {runtime}")]
    WorkspaceRuntime {
        workspace: WorkspaceId,
        runtime: RuntimeId,
    },
    #[error("tab {tab} references missing workspace {workspace}")]
    TabWorkspace { tab: TabId, workspace: WorkspaceId },
    #[error("pane {pane} references missing tab {tab}")]
    PaneTab { pane: PaneId, tab: TabId },
    #[error("pane {pane} workspace/runtime disagree with its tab")]
    PaneParents { pane: PaneId },
    #[error("tab {tab} pane_ids do not equal its layout leaves in depth-first order")]
    LayoutLeaves { tab: TabId },
    #[error("tab {tab} has a split ratio outside (0, 1)")]
    LayoutRatio { tab: TabId },
    #[error("tab {tab} is zoomed on a pane that is not one of several in its layout")]
    ZoomedPane { tab: TabId },
    #[error("tab {tab} lists pane {pane} which is missing or belongs to another tab")]
    TabPane { tab: TabId, pane: PaneId },
    #[error("pane {pane} is not listed in its tab's pane_ids")]
    PaneNotInTab { pane: PaneId },
    #[error("pane {pane} references missing terminal {terminal}")]
    PaneTerminal { pane: PaneId, terminal: TerminalId },
    #[error("pane {pane} references terminal {terminal} of another runtime")]
    PaneTerminalRuntime { pane: PaneId, terminal: TerminalId },
    #[error("terminal {terminal} references missing runtime {runtime}")]
    TerminalRuntime {
        terminal: TerminalId,
        runtime: RuntimeId,
    },
}

/// Why a patch or snapshot was not applied. The previous state is always kept.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CatalogError {
    #[error("patch is for machine {got}, catalog is {expected}")]
    MachineMismatch { expected: MachineId, got: MachineId },
    #[error("patch base revision {got} does not match current revision {current}")]
    BaseRevisionMismatch { current: Revision, got: Revision },
    #[error("patch both upserts and deletes {entity} {id}")]
    UpsertAndDelete { entity: &'static str, id: String },
    #[error("integrity: {0}")]
    Integrity(#[from] IntegrityError),
}

impl CatalogError {
    /// Every rejection means the local copy can no longer follow the stream:
    /// the caller must re-watch and install a new snapshot.
    pub fn requires_resync(&self) -> bool {
        true
    }
}

/// The catalog of one machine.
#[derive(Debug, Clone, PartialEq)]
pub struct CatalogState {
    machine_id: MachineId,
    revision: Revision,
    home: Option<String>,
    runtimes: BTreeMap<RuntimeId, Runtime>,
    workspaces: BTreeMap<WorkspaceId, Workspace>,
    tabs: BTreeMap<TabId, Tab>,
    panes: BTreeMap<PaneId, Pane>,
    terminals: BTreeMap<TerminalId, Terminal>,
}

fn index<K: Ord + Clone + ToString, V>(
    entity: &'static str,
    items: Vec<V>,
    key: impl Fn(&V) -> &K,
) -> Result<BTreeMap<K, V>, IntegrityError> {
    let mut out = BTreeMap::new();
    for item in items {
        let k = key(&item).clone();
        if out.contains_key(&k) {
            return Err(IntegrityError::DuplicateId {
                entity,
                id: k.to_string(),
            });
        }
        out.insert(k, item);
    }
    Ok(out)
}

impl CatalogState {
    /// Builds a state from a snapshot, validating it.
    pub fn from_snapshot(snapshot: CatalogSnapshot) -> Result<Self, CatalogError> {
        let state = CatalogState {
            machine_id: snapshot.machine_id,
            revision: snapshot.revision,
            home: snapshot.home,
            runtimes: index("runtime", snapshot.runtimes, |r: &Runtime| &r.id)?,
            workspaces: index("workspace", snapshot.workspaces, |w: &Workspace| &w.id)?,
            tabs: index("tab", snapshot.tabs, |t: &Tab| &t.id)?,
            panes: index("pane", snapshot.panes, |p: &Pane| &p.id)?,
            terminals: index("terminal", snapshot.terminals, |t: &Terminal| &t.id)?,
        };
        state.validate()?;
        Ok(state)
    }

    /// Replaces the whole state with a snapshot. On error the old state is kept.
    pub fn install_snapshot(&mut self, snapshot: CatalogSnapshot) -> Result<(), CatalogError> {
        *self = CatalogState::from_snapshot(snapshot)?;
        Ok(())
    }

    /// Applies a patch atomically. On error the old state is kept.
    pub fn apply_patch(&mut self, patch: &CatalogPatch) -> Result<(), CatalogError> {
        if patch.machine_id != self.machine_id {
            return Err(CatalogError::MachineMismatch {
                expected: self.machine_id.clone(),
                got: patch.machine_id.clone(),
            });
        }
        if patch.base_revision != self.revision {
            return Err(CatalogError::BaseRevisionMismatch {
                current: self.revision.clone(),
                got: patch.base_revision.clone(),
            });
        }
        let up = &patch.upserts;
        let upserted: BTreeSet<(&'static str, &str)> = up
            .runtimes
            .iter()
            .map(|x| ("runtime", x.id.as_str()))
            .chain(up.workspaces.iter().map(|x| ("workspace", x.id.as_str())))
            .chain(up.tabs.iter().map(|x| ("tab", x.id.as_str())))
            .chain(up.panes.iter().map(|x| ("pane", x.id.as_str())))
            .chain(up.terminals.iter().map(|x| ("terminal", x.id.as_str())))
            .collect();
        // Duplicates inside one upsert collection are as ambiguous as duplicates in a snapshot.
        let count = up.runtimes.len()
            + up.workspaces.len()
            + up.tabs.len()
            + up.panes.len()
            + up.terminals.len();
        if upserted.len() != count {
            let dup = first_duplicate(patch);
            return Err(IntegrityError::DuplicateId {
                entity: dup.0,
                id: dup.1,
            }
            .into());
        }

        let mut next = self.clone();
        for d in &patch.deletes {
            let entity: &'static str = match d.entity {
                EntityKind::Runtime => "runtime",
                EntityKind::Workspace => "workspace",
                EntityKind::Tab => "tab",
                EntityKind::Pane => "pane",
                EntityKind::Terminal => "terminal",
                // Something this version never stored; nothing to remove.
                EntityKind::Unknown(_) => continue,
            };
            if upserted.contains(&(entity, d.id.as_str())) {
                return Err(CatalogError::UpsertAndDelete {
                    entity,
                    id: d.id.clone(),
                });
            }
            let id = d.id.as_str();
            match d.entity {
                EntityKind::Runtime => {
                    next.runtimes.remove(id);
                }
                EntityKind::Workspace => {
                    next.workspaces.remove(id);
                }
                EntityKind::Tab => {
                    next.tabs.remove(id);
                }
                EntityKind::Pane => {
                    next.panes.remove(id);
                }
                EntityKind::Terminal => {
                    next.terminals.remove(id);
                }
                EntityKind::Unknown(_) => {}
            }
        }
        for r in &up.runtimes {
            next.runtimes.insert(r.id.clone(), r.clone());
        }
        for w in &up.workspaces {
            next.workspaces.insert(w.id.clone(), w.clone());
        }
        for t in &up.tabs {
            next.tabs.insert(t.id.clone(), t.clone());
        }
        for p in &up.panes {
            next.panes.insert(p.id.clone(), p.clone());
        }
        for t in &up.terminals {
            next.terminals.insert(t.id.clone(), t.clone());
        }
        next.revision = patch.revision.clone();
        next.validate()?;
        *self = next;
        Ok(())
    }

    /// Checks every referential and structural rule.
    pub fn validate(&self) -> Result<(), IntegrityError> {
        for r in self.runtimes.values() {
            if r.machine_id != self.machine_id {
                return Err(IntegrityError::RuntimeMachine {
                    runtime: r.id.clone(),
                    machine: r.machine_id.clone(),
                });
            }
        }
        for w in self.workspaces.values() {
            if !self.runtimes.contains_key(&w.runtime_id) {
                return Err(IntegrityError::WorkspaceRuntime {
                    workspace: w.id.clone(),
                    runtime: w.runtime_id.clone(),
                });
            }
        }
        for t in self.terminals.values() {
            if !self.runtimes.contains_key(&t.runtime_id) {
                return Err(IntegrityError::TerminalRuntime {
                    terminal: t.id.clone(),
                    runtime: t.runtime_id.clone(),
                });
            }
            // parent_terminal_id may point to another machine: not validated.
        }
        for t in self.tabs.values() {
            if !self.workspaces.contains_key(&t.workspace_id) {
                return Err(IntegrityError::TabWorkspace {
                    tab: t.id.clone(),
                    workspace: t.workspace_id.clone(),
                });
            }
            // An empty tab (`layout: null`) has no leaves, so `pane_ids` must be empty.
            let leaves = t
                .layout
                .as_ref()
                .map(PaneLayout::leaves)
                .unwrap_or_default();
            if leaves.len() != t.pane_ids.len()
                || leaves.iter().zip(&t.pane_ids).any(|(a, b)| *a != b)
            {
                return Err(IntegrityError::LayoutLeaves { tab: t.id.clone() });
            }
            if t.zoomed_pane_id
                .as_ref()
                .is_some_and(|z| t.pane_ids.len() < 2 || !t.pane_ids.contains(z))
            {
                return Err(IntegrityError::ZoomedPane { tab: t.id.clone() });
            }
            let mut seen = BTreeSet::new();
            for p in &t.pane_ids {
                if !seen.insert(p) {
                    return Err(IntegrityError::LayoutLeaves { tab: t.id.clone() });
                }
                match self.panes.get(p) {
                    Some(pane) if pane.tab_id == t.id => {}
                    _ => {
                        return Err(IntegrityError::TabPane {
                            tab: t.id.clone(),
                            pane: p.clone(),
                        })
                    }
                }
            }
            if t.layout
                .as_ref()
                .map(PaneLayout::ratios)
                .unwrap_or_default()
                .iter()
                .any(|r| !(r.is_finite() && *r > 0.0 && *r < 1.0))
            {
                return Err(IntegrityError::LayoutRatio { tab: t.id.clone() });
            }
        }
        for p in self.panes.values() {
            let Some(tab) = self.tabs.get(&p.tab_id) else {
                return Err(IntegrityError::PaneTab {
                    pane: p.id.clone(),
                    tab: p.tab_id.clone(),
                });
            };
            let ws = &self.workspaces[&tab.workspace_id];
            if p.workspace_id != tab.workspace_id || p.runtime_id != ws.runtime_id {
                return Err(IntegrityError::PaneParents { pane: p.id.clone() });
            }
            if !tab.pane_ids.contains(&p.id) {
                return Err(IntegrityError::PaneNotInTab { pane: p.id.clone() });
            }
            if let PaneContent::Terminal { terminal_id } = &p.content {
                match self.terminals.get(terminal_id) {
                    None => {
                        return Err(IntegrityError::PaneTerminal {
                            pane: p.id.clone(),
                            terminal: terminal_id.clone(),
                        })
                    }
                    Some(term) if term.runtime_id != p.runtime_id => {
                        return Err(IntegrityError::PaneTerminalRuntime {
                            pane: p.id.clone(),
                            terminal: terminal_id.clone(),
                        })
                    }
                    Some(_) => {}
                }
            }
        }
        Ok(())
    }

    /// The state as a snapshot (collections sorted by ID).
    pub fn to_snapshot(&self) -> CatalogSnapshot {
        CatalogSnapshot {
            machine_id: self.machine_id.clone(),
            revision: self.revision.clone(),
            home: self.home.clone(),
            runtimes: self.runtimes.values().cloned().collect(),
            workspaces: self.workspaces.values().cloned().collect(),
            tabs: self.tabs.values().cloned().collect(),
            panes: self.panes.values().cloned().collect(),
            terminals: self.terminals.values().cloned().collect(),
        }
    }

    pub fn machine_id(&self) -> &MachineId {
        &self.machine_id
    }
    /// The source's home directory (`None`: an older source did not say).
    pub fn home(&self) -> Option<&str> {
        self.home.as_deref()
    }
    pub fn revision(&self) -> &Revision {
        &self.revision
    }
    pub fn runtimes(&self) -> impl Iterator<Item = &Runtime> {
        self.runtimes.values()
    }
    pub fn workspaces(&self) -> impl Iterator<Item = &Workspace> {
        self.workspaces.values()
    }
    pub fn tabs(&self) -> impl Iterator<Item = &Tab> {
        self.tabs.values()
    }
    pub fn panes(&self) -> impl Iterator<Item = &Pane> {
        self.panes.values()
    }
    pub fn terminals(&self) -> impl Iterator<Item = &Terminal> {
        self.terminals.values()
    }
    pub fn runtime(&self, id: &str) -> Option<&Runtime> {
        self.runtimes.get(id)
    }
    pub fn workspace(&self, id: &str) -> Option<&Workspace> {
        self.workspaces.get(id)
    }
    pub fn tab(&self, id: &str) -> Option<&Tab> {
        self.tabs.get(id)
    }
    pub fn pane(&self, id: &str) -> Option<&Pane> {
        self.panes.get(id)
    }
    pub fn terminal(&self, id: &str) -> Option<&Terminal> {
        self.terminals.get(id)
    }

    /// Panes that show `terminal_id`.
    pub fn panes_of_terminal(&self, terminal_id: &str) -> Vec<&Pane> {
        self.panes
            .values()
            .filter(|p| p.content.terminal_id().map(|t| t.as_str()) == Some(terminal_id))
            .collect()
    }

    /// The terminal's status alerts are muted: its own `muted`, or a muted
    /// tab shows it (any of its panes). An unplaced terminal is muted only by
    /// its own flag; a terminal this catalog does not have is not muted.
    pub fn alerts_muted(&self, terminal_id: &str) -> bool {
        let Some(t) = self.terminal(terminal_id) else {
            return false;
        };
        t.muted
            || self
                .panes_of_terminal(terminal_id)
                .iter()
                .any(|p| self.tab(p.tab_id.as_str()).is_some_and(|tab| tab.muted))
    }

    /// Terminals referenced by no pane and without a parent ("未放置"),
    /// optionally restricted to one runtime. Sorted by ID.
    pub fn unplaced_terminals(&self, runtime_id: Option<&str>) -> Vec<&Terminal> {
        let placed: BTreeSet<&TerminalId> = self
            .panes
            .values()
            .filter_map(|p| p.content.terminal_id())
            .collect();
        self.terminals
            .values()
            .filter(|t| runtime_id.is_none_or(|r| t.runtime_id.as_str() == r))
            .filter(|t| t.parent_terminal_id.is_none() && !placed.contains(&t.id))
            .collect()
    }

    /// Terminals whose `parent_terminal_id` is `parent` (the parent itself may be on
    /// another machine). Sorted by ID.
    pub fn children_of(&self, parent: &str) -> Vec<&Terminal> {
        self.terminals
            .values()
            .filter(|t| t.parent_terminal_id.as_ref().map(|p| p.as_str()) == Some(parent))
            .collect()
    }
}

fn first_duplicate(patch: &CatalogPatch) -> (&'static str, String) {
    fn dup<'a>(ids: impl Iterator<Item = &'a str>) -> Option<String> {
        let mut seen = BTreeSet::new();
        for id in ids {
            if !seen.insert(id) {
                return Some(id.to_owned());
            }
        }
        None
    }
    let up = &patch.upserts;
    if let Some(id) = dup(up.runtimes.iter().map(|x| x.id.as_str())) {
        return ("runtime", id);
    }
    if let Some(id) = dup(up.workspaces.iter().map(|x| x.id.as_str())) {
        return ("workspace", id);
    }
    if let Some(id) = dup(up.tabs.iter().map(|x| x.id.as_str())) {
        return ("tab", id);
    }
    if let Some(id) = dup(up.panes.iter().map(|x| x.id.as_str())) {
        return ("pane", id);
    }
    (
        "terminal",
        dup(up.terminals.iter().map(|x| x.id.as_str())).unwrap_or_default(),
    )
}
