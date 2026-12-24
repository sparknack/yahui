//! Management commands (docs/02-gateway/02.06) on herdr-core, in the two
//! write tiers of 02.05 "写入分两层":
//!
//! - tier 1 (labels): `terminal.run` with `herdr.space`/`herdr.tab` labels,
//!   `terminal.label`, `terminal.keep`, `terminal.kill`, `terminal.rm`;
//! - tier 2 (document): read the latest `herdr-app` document, fold in the
//!   pending reconcile, apply the edit, write with compare-and-set; on a
//!   version conflict re-read and re-apply once, else `layout_conflict`.
//!
//! A command that adds a terminal to the arrangement writes the document as
//! well whenever one exists and is understood, also where labels alone could
//! place the terminal (unnamed `workspace.create`/`tab.create`, placed
//! `terminal.create`); without one it stays labels only.
//!
//! Object ids in commands are this core's native ids: space, tab and pane
//! (node) ids of the document, terminal addresses (`t7`). Mapping them to
//! Yahui's public ids is the source's business.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::time::Duration;

use herdr_app_doc::Document;
use serde_json::{Value, json};
use yahui_protocol::command::*;
use yahui_protocol::{ApiError, ApiErrorCode, PaneId, Retry, TabId};

use crate::arrange::{Arrangement, Workspace};
use crate::backend::{Backend, DOC_NAME};
use crate::document::{self, DocKind, DocState};
use crate::edit::{self, Destination, EditError, EditResult, Reconciled, SPACE_LABEL, Side, TAB_LABEL, fresh_id};
use crate::error;
use crate::repo;
use crate::terminals::{Terminals, is_local, is_live};
use crate::tree::Axis;

/// `herdr.seen`: the last turn a person looked at. A terminal a client
/// starts gets `herdr.seen=0`.
pub const SEEN_LABEL: &str = "herdr.seen";

/// The turn a terminal's `herdr.seen` label (`label`: its value) says a
/// person last looked at; `None` when the label is missing or not a number
/// (a missing label is not `0`).
pub fn seen_turn(label: Option<&str>) -> Option<u64> {
    label.and_then(|v| v.trim().parse().ok())
}

/// What a person looking at a terminal at `turn` writes to its
/// `herdr.seen`: `turn` when the
/// label is missing or lower; `None` when it already says this turn or a
/// later one (written only to raise it).
pub fn seen_to_write(label: Option<&str>, turn: u64) -> Option<String> {
    match seen_turn(label) {
        Some(seen) if seen >= turn => None,
        _ => Some(turn.to_string()),
    }
}

/// Command kinds that work without an understood document (labels only
/// then; with an understood document the creates among them write it too).
pub const TIER1: &[&str] = &[
    "workspace.create",
    "tab.create",
    "terminal.create",
    "terminal.create:unplaced",
    "terminal.end",
    "terminal.remove",
    "terminal.unplace",
    "worktree.create",
    "worktree.open",
    "worktree.list",
];

/// Command kinds that always edit the document (tier 2).
pub const TIER2: &[&str] = &[
    "workspace.rename",
    // An empty label gives it its automatic name again (informational).
    "workspace.rename:auto",
    "workspace.move",
    "workspace.move:group",
    "workspace.close",
    "workspace.close:keep",
    "workspace.close:group",
    "tab.rename",
    "tab.rename:auto",
    "tab.move",
    "tab.close",
    "tab.close:keep",
    // A new tab showing an existing unplaced terminal.
    "tab.create:existing",
    "pane.split",
    "pane.split:existing",
    "pane.close",
    "pane.close:keep",
    "pane.rename",
    "pane.move",
    // A destination in another workspace of the runtime.
    "pane.move:other_workspace",
    // A destination in the pane's own tab; left of and above a pane.
    "pane.move:same_tab",
    "pane.move:left_up",
    "pane.swap",
    "pane.swap:cross_tab",
    "layout.set_ratio",
    "worktree.remove",
    "worktree.remove:path",
];

/// The capability list for a document state: everything while the document
/// is missing or understood; tier 1 only while it is not understood.
pub fn capabilities(doc: &DocKind) -> Vec<String> {
    let mut v: Vec<String> = TIER1.iter().map(|s| s.to_string()).collect();
    if !matches!(doc, DocKind::NotUnderstood(_)) {
        v.extend(TIER2.iter().map(|s| s.to_string()));
    }
    v
}

/// `pane.split` puts the new pane right of or below its pane only.
fn split_axis(d: &PaneDirection) -> Result<Axis, ApiError> {
    match d {
        PaneDirection::Right => Ok(Axis::Row),
        PaneDirection::Down => Ok(Axis::Column),
        PaneDirection::Left | PaneDirection::Up => Err(error::invalid(format!("pane.split takes right or down, not {d}"))),
        PaneDirection::Unknown(w) => Err(error::invalid(format!("unknown direction {w:?}"))),
    }
}

/// The side of `beside_pane_id` a moved pane lands on.
fn move_side(d: &PaneDirection) -> Result<Side, ApiError> {
    match d {
        PaneDirection::Right => Ok(Side::Right),
        PaneDirection::Down => Ok(Side::Down),
        PaneDirection::Left => Ok(Side::Left),
        PaneDirection::Up => Ok(Side::Up),
        PaneDirection::Unknown(w) => Err(error::invalid(format!("unknown direction {w:?}"))),
    }
}

/// The document destination of `pane.move` into a tab (the tab may be the
/// pane's own); the direction defaults to right.
fn tab_destination(tab: &TabId, beside: Option<&PaneId>, direction: Option<&PaneDirection>) -> Result<Destination, ApiError> {
    Ok(Destination::Tab {
        tab: tab.as_str().to_owned(),
        beside: beside.map(|b| b.as_str().to_owned()),
        side: move_side(direction.unwrap_or(&PaneDirection::Right))?,
    })
}

/// What an edit sees besides the document: the core's terminals (fresh) and
/// what folding the pending reconcile into the document changed.
pub(crate) struct Pass<'a> {
    #[allow(dead_code)]
    pub terminals: &'a Terminals,
    pub folded: &'a Reconciled,
}

impl Backend {
    /// The capability list for the document as it is now.
    pub fn capabilities(&self) -> Vec<String> {
        capabilities(&self.snapshot().document.state.kind())
    }

    fn require_writable(&self) -> Result<(), ApiError> {
        if let DocState::NotUnderstood { reason, .. } = &self.snapshot().document.state {
            return Err(error::not_supported(format!(
                "the herdr-app layout document is not understood ({reason}): layout changes are off, only terminal and label commands work"
            )));
        }
        Ok(())
    }

    /// Runs one management command.
    pub async fn execute(&self, command: &ManagementCommand) -> Result<ManagementResult, ApiError> {
        use ManagementCommand as M;
        self.client()?;
        let caps = self.capabilities();
        if !command.supported_by(&caps) {
            return Err(error::not_supported(format!("{} is not available now", command.kind())));
        }
        Ok(match command {
            M::WorkspaceCreate(c) => ManagementResult::WorkspaceCreated(self.workspace_create(&c.folder, c.label.as_deref()).await?),
            M::WorkspaceRename(c) => {
                self.require_writable()?;
                let (id, label) = (c.workspace_id.as_str(), c.label.clone());
                self.write(HashSet::new(), |doc, _| edit::rename_space(doc, id, &label)).await?;
                ManagementResult::Empty
            }
            M::WorkspaceMove(c) => {
                self.require_writable()?;
                let before = c.before_workspace_id.as_ref().map(|b| b.as_str().to_owned());
                let block = match c.group {
                    Some(true) => group_block(&self.arrangement(), c.workspace_id.as_str()),
                    _ => None,
                };
                match block {
                    Some(block) => {
                        if before.as_ref().is_some_and(|b| block.contains(b)) {
                            return Err(error::invalid("before_workspace_id is a member of the moved group"));
                        }
                        // The parent, then its members, each before `before`
                        // (or at the end): one block, in that order.
                        self.write(HashSet::new(), |doc, _| {
                            for id in &block {
                                edit::move_space(doc, id, before.as_deref())?;
                            }
                            Ok(())
                        })
                        .await?;
                    }
                    None => {
                        self.write(HashSet::new(), |doc, _| edit::move_space(doc, c.workspace_id.as_str(), before.as_deref())).await?;
                    }
                }
                ManagementResult::Empty
            }
            M::WorkspaceClose(c) => {
                // One space closes; its members stay.
                let block = match c.group {
                    Some(true) => group_block(&self.arrangement(), c.workspace_id.as_str()),
                    _ => None,
                };
                match block {
                    Some(block) => self.workspaces_close(&block, &c.terminals).await?,
                    None => self.workspace_close(c.workspace_id.as_str(), &c.terminals).await?,
                }
                ManagementResult::Empty
            }
            M::TabCreate(c) => ManagementResult::TabCreated(match &c.terminal_id {
                Some(t) => {
                    if c.folder.is_some() {
                        return Err(error::invalid("tab.create takes a folder or a terminal_id, not both"));
                    }
                    self.tab_create_existing(c.workspace_id.as_str(), c.label.as_deref(), t.as_str()).await?
                }
                None => self.tab_create(c.workspace_id.as_str(), c.label.as_deref(), c.folder.as_deref()).await?,
            }),
            M::TabRename(c) => {
                self.require_writable()?;
                self.write(HashSet::new(), |doc, _| edit::rename_tab(doc, c.tab_id.as_str(), &c.label)).await?;
                ManagementResult::Empty
            }
            M::TabMove(c) => {
                self.require_writable()?;
                let before = c.before_tab_id.as_ref().map(|b| b.as_str().to_owned());
                self.write(HashSet::new(), |doc, _| edit::move_tab(doc, c.tab_id.as_str(), before.as_deref())).await?;
                ManagementResult::Empty
            }
            M::TabClose(c) => {
                self.tab_close(c.tab_id.as_str(), &c.terminals).await?;
                ManagementResult::Empty
            }
            M::PaneSplit(c) => ManagementResult::PaneSplit(self.pane_split(c).await?),
            M::PaneClose(c) => {
                self.pane_close(c.pane_id.as_str(), &c.terminal).await?;
                ManagementResult::Empty
            }
            M::PaneRename(c) => {
                self.require_writable()?;
                self.write(HashSet::new(), |doc, _| edit::rename_pane(doc, c.pane_id.as_str(), &c.title)).await?;
                ManagementResult::Empty
            }
            M::PaneMove(c) => ManagementResult::PaneMoved(self.pane_move(c).await?),
            M::PaneSwap(c) => {
                self.pane_swap(c.pane_id.as_str(), c.with_pane_id.as_str()).await?;
                ManagementResult::Empty
            }
            // herdr-core has no zoom (no `pane.zoom` capability; clients maximize locally).
            M::PaneZoom(_) => return Err(error::not_supported("herdr-core has no pane zoom")),
            // The Yahui source runs launches (its backend's `launch_agent`).
            M::AgentLaunch(_) | M::LaunchAnswer(_) | M::LaunchSend(_) => {
                return Err(error::not_supported("agent launches are run by the source, not executed as commands"))
            }
            // The Yahui source keeps mutes in its own state store.
            M::TabMute(_) | M::TerminalMute(_) => {
                return Err(error::not_supported("mutes are kept by the source, not executed as commands"))
            }
            // The Yahui source asks for it through `terminal_seen`.
            M::TerminalSeen(_) => {
                return Err(error::not_supported("terminal.seen is not executed as a command; see Backend::terminal_seen"))
            }
            M::LayoutSetRatio(c) => {
                self.require_writable()?;
                let mut path = Vec::new();
                for b in &c.path {
                    path.push(match b {
                        SplitBranch::First => false,
                        SplitBranch::Second => true,
                        SplitBranch::Unknown(w) => return Err(error::invalid(format!("unknown path step {w:?}"))),
                    });
                }
                self.write(HashSet::new(), |doc, _| edit::set_ratio(doc, c.tab_id.as_str(), &path, c.ratio)).await?;
                ManagementResult::Empty
            }
            M::TerminalCreate(c) => ManagementResult::TerminalCreated(self.terminal_create(c).await?),
            M::TerminalEnd(c) => {
                self.kill(&[c.terminal_id.as_str().to_owned()]).await?;
                ManagementResult::Empty
            }
            M::TerminalRemove(c) => {
                self.call("terminal.rm", json!({"terminal": c.terminal_id.as_str()})).await?;
                ManagementResult::Empty
            }
            M::TerminalUnplace(c) => {
                self.terminal_unplace(c.terminal_id.as_str()).await?;
                ManagementResult::Empty
            }
            M::WorktreeCreate(c) => ManagementResult::WorktreeCreated(self.worktree_create(c).await?),
            M::WorktreeOpen(c) => ManagementResult::WorktreeOpened(self.worktree_open(c).await?),
            M::WorktreeRemove(c) => {
                self.worktree_remove(c.workspace_id.as_str(), c.path.as_deref(), c.force).await?;
                ManagementResult::Empty
            }
        })
    }

    // ---- tier 1: terminals and labels ----------------------------------

    /// `terminal.run` (its env, and
    /// labels `herdr.space`/`herdr.tab`/`herdr.seen=0` for a placed terminal).
    async fn spawn(
        &self,
        argv: Option<&[String]>,
        cwd: Option<&str>,
        name: Option<&str>,
        place: Option<(&str, &str)>,
        keep: bool,
    ) -> Result<String, ApiError> {
        let mut labels = BTreeMap::new();
        labels.insert(SEEN_LABEL.to_owned(), "0".to_owned());
        if let Some((space, tab)) = place {
            labels.insert(SPACE_LABEL.to_owned(), space.to_owned());
            labels.insert(TAB_LABEL.to_owned(), tab.to_owned());
        }
        let mut params = json!({
            "argv": argv.unwrap_or_default(),
            "env": {"TERM": "xterm-256color", "COLORTERM": "truecolor", "TERM_PROGRAM": "herdr"},
            "labels": labels,
            "keep": keep,
        });
        if let Some(cwd) = cwd.filter(|c| !c.is_empty()) {
            params["cwd"] = cwd.into();
        }
        if let Some(name) = name.filter(|n| !n.is_empty()) {
            params["name"] = name.into();
        }
        let r = self.call("terminal.run", params).await?;
        r["address"]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| ApiError::new("backend_error", format!("terminal.run returned no address: {r}"), Retry::Never))
    }

    /// A person looked at the terminal `address` (`terminal.seen`): its
    /// `herdr.seen` is raised to its `turn`, or written where it is missing
    /// ([`seen_to_write`]); nothing to raise makes no call. Shared with every
    /// other client of the core through the label.
    pub async fn terminal_seen(&self, address: &str) -> Result<(), ApiError> {
        self.client()?;
        let write = {
            let snap = self.snapshot();
            let t = snap.terminals.get(address).ok_or_else(|| {
                ApiError::new(ApiErrorCode::TargetStale, format!("herdr-core has no terminal {address}"), Retry::AfterResync)
            })?;
            seen_to_write(t.labels.get(SEEN_LABEL).map(String::as_str), t.turn)
        };
        match write {
            Some(turn) => self.label(address, json!({SEEN_LABEL: turn})).await,
            None => Ok(()),
        }
    }

    async fn label(&self, address: &str, labels: Value) -> Result<(), ApiError> {
        self.call("terminal.label", json!({"terminal": address, "labels": labels})).await.map(|_| ())
    }

    async fn set_keep(&self, address: &str, keep: bool) -> Result<(), ApiError> {
        self.call("terminal.keep", json!({"terminal": address, "keep": keep})).await.map(|_| ())
    }

    /// Takes a terminal out of the arrangement for good: its labels go (else
    /// the reconcile would place it again) and it is no longer kept.
    async fn park(&self, address: &str) -> Result<(), ApiError> {
        self.label(address, json!({SPACE_LABEL: "", TAB_LABEL: ""})).await?;
        ignore_gone(self.set_keep(address, false).await)
    }

    /// Labels a running terminal into a space and tab and keeps it.
    async fn place_labels(&self, address: &str, space: &str, tab: &str) -> Result<(), ApiError> {
        self.label(address, json!({SPACE_LABEL: space, TAB_LABEL: tab})).await?;
        self.set_keep(address, true).await
    }

    /// Ends terminals; ones already finished or gone count as ended.
    async fn kill(&self, addresses: &[String]) -> Result<(), ApiError> {
        for a in addresses {
            ignore_gone(self.call("terminal.kill", json!({"terminal": a})).await.map(|_| ()))?;
        }
        Ok(())
    }

    /// Ends the terminals a close takes with it, and their sub-agents
    /// ([`edit::kill_tree`]), and removes their records: a closed pane, tab or
    /// workspace leaves no finished terminal behind. One that outlived the
    /// kill stays listed (still running, then finished).
    async fn end_and_remove(&self, roots: &[String]) -> Result<(), ApiError> {
        let doomed = edit::kill_tree(&self.snapshot().terminals, roots);
        self.kill(&doomed).await?;
        for a in &doomed {
            match self.call("terminal.rm", json!({"terminal": a})).await {
                Err(e) if matches!(error::backend_kind(&e), Some("live" | "not_found")) => {}
                r => r.map(|_| ())?,
            }
        }
        Ok(())
    }

    /// The core's terminals now, all of them (finished too), this machine only.
    /// A write decides from these which panes are stale (`edit::is_gone`): a
    /// terminal of this machine whose record does not decode must not count
    /// as gone, so then no write is made at all. Another machine's records are
    /// not needed and do not stop it.
    async fn fresh_terminals(&self) -> Result<Terminals, ApiError> {
        let mut r = self.call("terminal.list", json!({"all": true})).await?;
        let records = match r["terminals"].take() {
            Value::Array(records) => records,
            _ => return Err(ApiError::new("backend_error", "terminal.list: no terminals", Retry::Never)),
        };
        let (list, skipped) = hc_client::events::decode_records(records);
        if let Some(s) = skipped.iter().find(|s| s.address.as_deref().is_none_or(is_local)) {
            tracing::warn!(terminal = s.address.as_deref().unwrap_or("?"), error = %s.error, "a terminal record does not decode; the layout is not written");
            return Err(ApiError::new("backend_error", format!("a terminal record does not decode ({})", s.error), Retry::Never));
        }
        Ok(list.into_iter().filter(|t| is_local(&t.address)).map(|t| (t.address.clone(), t)).collect())
    }

    // ---- tier 2: the document ------------------------------------------

    /// Read, fold the pending reconcile, edit, compare-and-set; once more on
    /// a conflict. `skip`: terminals the edit places itself. A missing
    /// document is created (from an empty one).
    async fn write<T>(&self, skip: HashSet<String>, edit: impl FnMut(&mut Document, &Pass) -> EditResult<T>) -> Result<T, ApiError> {
        let written = self.write_doc(skip, true, edit).await?;
        Ok(written.expect("a write that may create the document always writes"))
    }

    /// [`Self::write`] for a command that adds a terminal by labels: only
    /// while a document exists and is understood (as read now); otherwise
    /// nothing is written and the result is `None` (labels only).
    async fn write_if_understood<T>(&self, skip: HashSet<String>, edit: impl FnMut(&mut Document, &Pass) -> EditResult<T>) -> Result<Option<T>, ApiError> {
        self.write_doc(skip, false, edit).await
    }

    async fn write_doc<T>(
        &self,
        skip: HashSet<String>,
        create: bool,
        mut edit: impl FnMut(&mut Document, &Pass) -> EditResult<T>,
    ) -> Result<Option<T>, ApiError> {
        let _one = self.inner.write_lock.lock().await;
        let home = self.home();
        let mut last_conflict = String::new();
        for attempt in 0..2u32 {
            let got = self.call("doc.get", json!({"name": DOC_NAME})).await?;
            let hook = self.inner.write_hook.lock().unwrap().clone();
            if let Some(hook) = hook {
                hook(attempt).await;
            }
            let version = got["version"].as_u64().unwrap_or(0);
            let mut doc = match (document::classify(got["value"].clone()), create) {
                (DocState::Understood(d), _) => d,
                (DocState::Missing, true) => Document { spaces: Some(vec![]), ..Default::default() },
                (_, false) => return Ok(None),
                (DocState::NotUnderstood { reason, .. }, true) => {
                    return Err(error::not_supported(format!("the herdr-app layout document is not understood ({reason})")));
                }
            };
            let terminals = self.fresh_terminals().await?;
            let folded = edit::fold_reconcile(&mut doc, &terminals, &skip, &home);
            let value = edit(&mut doc, &Pass { terminals: &terminals, folded: &folded }).map_err(error::edit)?;
            let body = serde_json::to_value(&doc).map_err(|e| ApiError::new("backend_error", e.to_string(), Retry::Never))?;
            // Nothing changed (a peer wrote the same first): no write.
            if got["value"] == body {
                return Ok(Some(value));
            }
            // An adopted terminal is kept before the document shows it, so a
            // failed keep fails the write (the caller retries) instead of
            // leaving a placed terminal that is not kept.
            for a in &folded.adopted {
                if terminals.get(&a.terminal).is_some_and(|t| !t.keep) {
                    self.set_keep(&a.terminal, true).await?;
                }
            }
            match self.call("doc.set", json!({"name": DOC_NAME, "value": body, "version": version})).await {
                Ok(r) => {
                    let new_version = r["version"].as_u64().unwrap_or(version + 1);
                    self.update(|s| {
                        if s.document.version < new_version {
                            s.document = document::DocSnapshot { state: DocState::Understood(doc), version: new_version };
                        }
                    });
                    return Ok(Some(value));
                }
                Err(e) if error::backend_kind(&e) == Some("conflict") => {
                    last_conflict = e.message;
                    continue;
                }
                Err(e) => return Err(e),
            }
        }
        Err(error::conflict(format!("the layout changed while this was being written, twice: {last_conflict}")))
    }

    // ---- helpers on the view -------------------------------------------

    fn workspace_of<'a>(&self, a: &'a Arrangement, id: &str) -> Result<&'a Workspace, ApiError> {
        a.workspace(id).ok_or_else(|| error::conflict(format!("no workspace {id:?}")))
    }

    /// Where a workspace is now: its first terminal's live folder, else the
    /// folder it was made in, else home (not the focused pane's folder:
    /// focus is per client here).
    fn place(&self, a: &Arrangement, w: &Workspace) -> String {
        let first = w.tabs.iter().flat_map(|t| t.panes.iter()).find_map(|p| p.content.terminal()).and_then(|t| a.terminals.get(t));
        first
            .and_then(|t| t.live_folder().map(str::to_owned))
            .or_else(|| (!w.folder.is_empty()).then(|| w.folder.clone()))
            .unwrap_or_else(|| self.home())
    }

    // ---- commands --------------------------------------------------------

    async fn workspace_create(&self, folder: &str, label: Option<&str>) -> Result<WorkspaceCreated, ApiError> {
        let name = label.map(str::trim).filter(|l| !l.is_empty()).map(str::to_owned);
        if name.is_some() {
            self.require_writable()?;
        }
        let (space, tab) = (fresh_id("sp"), fresh_id("tb"));
        let address = self.spawn(None, Some(folder), None, Some((&space, &tab)), true).await?;
        let fresh = fresh_id("p");
        let skip = HashSet::from([address.clone()]);
        let place = |doc: &mut Document, p: &Pass| {
            let pane = p.folded.pane_id_for(&address, &fresh);
            let block = edit::terminal_pane(&pane, &address);
            edit::add_space(doc, edit::new_space(&space, name.as_deref().unwrap_or(""), folder, edit::new_tab(&tab, "", block)));
            Ok(pane)
        };
        let pane = match &name {
            Some(_) => self.write(skip, place).await?,
            // Unnamed: written with the labels while there is a document to
            // write to; else labels only.
            None => self.write_if_understood(skip, place).await?.unwrap_or_else(|| edit::adopted_pane_id(&address)),
        };
        Ok(WorkspaceCreated {
            workspace_id: space.into(),
            tab_id: tab.into(),
            pane_id: pane.into(),
            terminal_id: address.into(),
        })
    }

    async fn tab_create(&self, workspace: &str, label: Option<&str>, folder: Option<&str>) -> Result<TabCreated, ApiError> {
        let a = self.arrangement();
        let w = self.workspace_of(&a, workspace)?;
        let name = label.map(str::trim).filter(|l| !l.is_empty()).map(str::to_owned);
        if name.is_some() {
            self.require_writable()?;
        }
        let cwd = folder.map(str::to_owned).unwrap_or_else(|| self.place(&a, w));
        let tab = fresh_id("tb");
        let address = self.spawn(None, Some(&cwd), None, Some((workspace, &tab)), true).await?;
        let fresh = fresh_id("p");
        let skip = HashSet::from([address.clone()]);
        let pane = match &name {
            Some(name) => {
                self.write(skip, |doc, p| {
                    let pane = p.folded.pane_id_for(&address, &fresh);
                    edit::add_tab(doc, workspace, edit::new_tab(&tab, name, edit::terminal_pane(&pane, &address)))?;
                    Ok(pane)
                })
                .await?
            }
            // Unnamed: where the labels put it, written while there is a
            // document; else labels only.
            None => self
                .write_if_understood(skip, |doc, p| {
                    let pane = p.folded.pane_id_for(&address, &fresh);
                    edit::place_terminal(doc, &address, workspace, Some(&tab), &cwd, &pane, &fresh_id("s"));
                    Ok(pane)
                })
                .await?
                .unwrap_or_else(|| edit::adopted_pane_id(&address)),
        };
        Ok(TabCreated { tab_id: tab.into(), pane_id: pane.into(), terminal_id: address.into() })
    }

    /// `tab.create:existing`: a new tab at the end of the workspace whose one
    /// pane shows an unplaced terminal. Labeled and kept first, before the
    /// document follows: from then on
    /// the terminal is placed by its labels whether or not the document
    /// write lands.
    ///
    /// Unnamed, the write is the one an unnamed `tab.create` makes: it never
    /// creates a missing document nor writes one not understood. When it
    /// does not land, the command still succeeds and the adoption writes the
    /// tab later, under the pane id it gives.
    ///
    /// Named, the write is a named `tab.create`'s (a missing document is
    /// created; one not understood, or a second conflict, fails it): a tab's
    /// name lives only in the document, the labels carry ids, and an adopted
    /// tab is unnamed. When it does not land, the labels and the keep are put
    /// back, so the terminal stays unplaced instead of being adopted into an
    /// unnamed tab, and the command fails.
    async fn tab_create_existing(&self, workspace: &str, label: Option<&str>, address: &str) -> Result<TabCreated, ApiError> {
        self.require_writable()?;
        let a = self.arrangement();
        self.workspace_of(&a, workspace)?;
        unplaced_live(&a, address)?;
        let name = label.map(str::trim).filter(|l| !l.is_empty()).map(str::to_owned);
        let was_kept = self.snapshot().terminals.get(address).is_some_and(|t| t.keep);
        let tab = fresh_id("tb");
        self.place_labels(address, workspace, &tab).await?;
        let fresh = fresh_id("p");
        let skip = HashSet::from([address.to_owned()]);
        let place = |doc: &mut Document, p: &Pass| -> EditResult<String> {
            let pane = p.folded.pane_id_for(address, &fresh);
            edit::add_tab(doc, workspace, edit::new_tab(&tab, name.as_deref().unwrap_or(""), edit::terminal_pane(&pane, address)))?;
            Ok(pane)
        };
        let pane = match &name {
            Some(_) => match self.write(skip, place).await {
                Ok(pane) => pane,
                Err(e) => {
                    // A reply that never came may hide a write that landed:
                    // then the document shows the terminal, and its labels
                    // must stay.
                    if e.code != ApiErrorCode::OutcomeUnknown {
                        self.unplace(address, was_kept).await;
                    }
                    return Err(e);
                }
            },
            None => match self.write_if_understood(skip, place).await {
                Ok(Some(pane)) => pane,
                Ok(None) => edit::adopted_pane_id(address),
                Err(e) => {
                    tracing::warn!(terminal = address, error = ?error::backend_kind(&e), code = ?e.code,
                        "the new tab is placed by its labels; the document write did not land");
                    edit::adopted_pane_id(address)
                }
            },
        };
        Ok(TabCreated { tab_id: tab.into(), pane_id: pane.into(), terminal_id: address.into() })
    }

    /// Undoes [`Self::place_labels`] of a terminal that was unplaced: its
    /// labels go, and it is kept only if it was before. A failure is logged:
    /// the labels then still place it (unnamed, by the adoption).
    async fn unplace(&self, address: &str, was_kept: bool) {
        let mut undone = self.label(address, json!({SPACE_LABEL: "", TAB_LABEL: ""})).await;
        if undone.is_ok() && !was_kept {
            undone = ignore_gone(self.set_keep(address, false).await);
        }
        if let Err(e) = undone {
            tracing::warn!(terminal = address, error = ?error::backend_kind(&e), code = ?e.code,
                "the labels of a tab that was not written stay; the adoption places it unnamed");
        }
    }

    /// Writes the pending reconcile into the document: the labeled terminals
    /// no pane shows are adopted (and kept), stale panes dropped. Only
    /// into a document that exists and is
    /// understood; nothing is written when the document already shows them.
    pub(crate) async fn adopt(&self) -> Result<(), ApiError> {
        self.client()?;
        self.write_if_understood(HashSet::new(), |_, _| Ok(())).await.map(|_| ())
    }

    async fn pane_split(&self, c: &PaneSplit) -> Result<PaneSplitResult, ApiError> {
        self.require_writable()?;
        let a = self.arrangement();
        let (w, t, p) = a.pane(c.pane_id.as_str()).ok_or_else(|| error::conflict(format!("no pane {:?}", c.pane_id.as_str())))?;
        let axis = split_axis(&c.direction)?;
        if let Some(r) = c.ratio
            && !(r > 0.0 && r < 1.0)
        {
            return Err(error::invalid(format!("ratio {r} is not between 0 and 1")));
        }
        let (space, tab) = (w.id.clone(), t.id.clone());
        let address = match &c.terminal {
            SplitTerminal::New { folder, argv } => {
                let cwd = folder.clone().unwrap_or_else(|| {
                    p.content
                        .terminal()
                        .and_then(|t| a.terminals.get(t))
                        .and_then(|t| t.live_folder().map(str::to_owned))
                        .unwrap_or_else(|| self.place(&a, w))
                });
                self.spawn(argv.as_deref(), Some(&cwd), None, Some((&space, &tab)), true).await?
            }
            SplitTerminal::Existing { terminal_id } => {
                let addr = terminal_id.as_str();
                unplaced_live(&a, addr)?;
                self.place_labels(addr, &space, &tab).await?;
                addr.to_owned()
            }
        };
        let fresh = fresh_id("p");
        let container = fresh_id("s");
        let target = c.pane_id.as_str().to_owned();
        let new_pane = self
            .write(HashSet::from([address.clone()]), |doc, p| {
                let pane = p.folded.pane_id_for(&address, &fresh);
                edit::split_pane(doc, &target, axis, c.ratio, edit::terminal_pane(&pane, &address), &container)?;
                Ok(pane)
            })
            .await?;
        Ok(PaneSplitResult { pane_id: new_pane.into(), terminal_id: address.into() })
    }

    async fn pane_close(&self, pane: &str, disposition: &TerminalDisposition) -> Result<(), ApiError> {
        self.require_writable()?;
        let a = self.arrangement();
        let (_, _, p) = a.pane(pane).ok_or_else(|| error::conflict(format!("no pane {pane:?}")))?;
        if let Some(address) = p.content.terminal() {
            match disposition {
                TerminalDisposition::Keep => self.park(address).await?,
                _ => self.end_and_remove(&[address.to_owned()]).await?,
            }
        }
        self.write(HashSet::new(), |doc, _| tolerate_gone(edit::remove_pane(doc, pane).map(|_| ()))).await
    }

    async fn pane_swap(&self, a_id: &str, b_id: &str) -> Result<(), ApiError> {
        self.require_writable()?;
        let a = self.arrangement();
        let ta = a.pane(a_id).ok_or_else(|| error::conflict(format!("no pane {a_id:?}")))?.2.content.terminal().map(str::to_owned);
        let tb = a.pane(b_id).ok_or_else(|| error::conflict(format!("no pane {b_id:?}")))?.2.content.terminal().map(str::to_owned);
        let (pa, pb) = self.write(HashSet::new(), |doc, _| edit::swap_panes(doc, a_id, b_id)).await?;
        // Panes that changed tabs carry their terminal's labels along.
        if pa != pb {
            for (t, (space, tab)) in [(ta, pa), (tb, pb)] {
                if let Some(t) = t {
                    self.label(&t, json!({SPACE_LABEL: space, TAB_LABEL: tab})).await?;
                }
            }
        }
        Ok(())
    }

    async fn pane_move(&self, c: &PaneMove) -> Result<PaneMoved, ApiError> {
        self.require_writable()?;
        let a = self.arrangement();
        let (w, _, p) = a.pane(c.pane_id.as_str()).ok_or_else(|| error::conflict(format!("no pane {:?}", c.pane_id.as_str())))?;
        let terminal = p.content.terminal().map(str::to_owned);
        let dest = match &c.destination {
            PaneDestination::Tab { tab_id, beside_pane_id, direction } => tab_destination(tab_id, beside_pane_id.as_ref(), direction.as_ref())?,
            PaneDestination::NewTab { new_tab_in } => Destination::NewTab { space: new_tab_in.as_str().to_owned(), tab: fresh_id("tb") },
            PaneDestination::NewWorkspace { .. } => {
                // The new space's folder is the pane's
                // live folder. Unknown: the folder of the workspace it leaves
                // (where its terminal was started), not home.
                let folder = terminal
                    .as_deref()
                    .and_then(|t| a.terminals.get(t))
                    .and_then(|t| t.live_folder().map(str::to_owned))
                    .unwrap_or_else(|| w.folder.clone());
                Destination::NewSpace { space: fresh_id("sp"), tab: fresh_id("tb"), folder }
            }
        };
        let container = fresh_id("s");
        let pane = c.pane_id.as_str().to_owned();
        let (space, tab) = self.write(HashSet::new(), |doc, _| edit::move_pane(doc, &pane, &dest, &container)).await?;
        if let Some(t) = terminal {
            self.label(&t, json!({SPACE_LABEL: space, TAB_LABEL: tab})).await?;
        }
        Ok(PaneMoved { pane_id: pane.into() })
    }

    async fn terminal_create(&self, c: &TerminalCreate) -> Result<TerminalCreated, ApiError> {
        let a = self.arrangement();
        let address = match &c.placement {
            Some(Placement { workspace_id, tab_id }) => {
                let w = self.workspace_of(&a, workspace_id.as_str())?;
                let tab = match tab_id {
                    Some(t) => {
                        if !w.tabs.iter().any(|x| x.id == t.as_str()) {
                            return Err(error::conflict(format!("no tab {:?} in workspace {:?}", t.as_str(), w.id)));
                        }
                        t.as_str().to_owned()
                    }
                    None => fresh_id("tb"),
                };
                let cwd = c.folder.clone().unwrap_or_else(|| self.place(&a, w));
                let space = w.id.clone();
                let address = self.spawn(c.argv.as_deref(), Some(&cwd), c.name.as_deref(), Some((&space, &tab)), true).await?;
                // Placed: where the labels put it, written while there is a
                // document; else labels only.
                let fresh = fresh_id("p");
                self.write_if_understood(HashSet::from([address.clone()]), |doc, p| {
                    let pane = p.folded.pane_id_for(&address, &fresh);
                    edit::place_terminal(doc, &address, &space, Some(&tab), &cwd, &pane, &fresh_id("s"));
                    Ok(())
                })
                .await?;
                address
            }
            None => {
                let cwd = c.folder.clone().unwrap_or_else(|| self.home());
                self.spawn(c.argv.as_deref(), Some(&cwd), c.name.as_deref(), None, false).await?
            }
        };
        Ok(TerminalCreated { terminal_id: address.into() })
    }

    async fn terminal_unplace(&self, address: &str) -> Result<(), ApiError> {
        self.park(address).await?;
        // The labels are gone; panes the document has go with a write. Which
        // panes is decided on the document as read under the write lock: an
        // adoption written just before the labels went is undone too.
        let addr = address.to_owned();
        self.write_if_understood(HashSet::new(), |doc, _| {
            let panes: Vec<String> = doc
                .spaces()
                .iter()
                .flat_map(edit::tabs)
                .flat_map(edit::tab_terminals)
                .filter(|(_, a)| *a == addr)
                .map(|(p, _)| p)
                .collect();
            for p in panes {
                tolerate_gone(edit::remove_pane(doc, &p).map(|_| ()))?;
            }
            Ok(())
        })
        .await?;
        Ok(())
    }

    async fn close_terminals(&self, addresses: Vec<String>, disposition: &TerminalDisposition) -> Result<(), ApiError> {
        match disposition {
            TerminalDisposition::Keep => {
                for a in &addresses {
                    if self.snapshot().terminals.get(a).is_some_and(is_live) {
                        self.park(a).await?;
                    }
                }
                Ok(())
            }
            _ => self.end_and_remove(&addresses).await,
        }
    }

    async fn workspace_close(&self, workspace: &str, disposition: &TerminalDisposition) -> Result<(), ApiError> {
        self.require_writable()?;
        let a = self.arrangement();
        self.workspace_of(&a, workspace)?;
        self.close_terminals(a.workspace_terminals(workspace), disposition).await?;
        self.write(HashSet::new(), |doc, _| tolerate_gone(edit::remove_space(doc, workspace).map(|_| ()))).await
    }

    /// Closes several workspaces in one document write (a worktree group).
    async fn workspaces_close(&self, ids: &[String], disposition: &TerminalDisposition) -> Result<(), ApiError> {
        self.require_writable()?;
        let a = self.arrangement();
        let mut terminals = Vec::new();
        for id in ids {
            self.workspace_of(&a, id)?;
            terminals.extend(a.workspace_terminals(id));
        }
        self.close_terminals(terminals, disposition).await?;
        self.write(HashSet::new(), |doc, _| {
            for id in ids {
                tolerate_gone(edit::remove_space(doc, id).map(|_| ()))?;
            }
            Ok(())
        })
        .await
    }

    async fn tab_close(&self, tab: &str, disposition: &TerminalDisposition) -> Result<(), ApiError> {
        self.require_writable()?;
        let a = self.arrangement();
        let (_, t) = a.tab(tab).ok_or_else(|| error::conflict(format!("no tab {tab:?}")))?;
        let addresses = t.panes.iter().filter_map(|p| p.content.terminal().map(str::to_owned)).collect();
        self.close_terminals(addresses, disposition).await?;
        self.write(HashSet::new(), |doc, _| tolerate_gone(edit::remove_tab(doc, tab).map(|_| ()))).await
    }

    // ---- worktrees -------------------------------------------------------

    async fn repo_of(&self, workspace: &str) -> Result<(Arrangement, repo::RepoInfo), ApiError> {
        let a = self.arrangement();
        let w = self.workspace_of(&a, workspace)?;
        let place = self.place(&a, w);
        let info = repo::repo_info(&place)
            .await
            .map_err(|e| error::git(e.to_string()))?
            .ok_or_else(|| error::invalid(format!("{place} is not in a git repository")))?;
        Ok((a, info))
    }

    /// The workspace showing a checkout: its place is in it, and not in a
    /// deeper checkout.
    fn workspace_showing(&self, a: &Arrangement, path: &str, all: &[repo::Checkout]) -> Option<String> {
        a.workspaces
            .iter()
            .find(|w| {
                let at = self.place(a, w);
                repo::inside(&at, path) && !all.iter().any(|c| c.path != path && c.path.len() > path.len() && repo::inside(&at, &c.path))
            })
            .map(|w| w.id.clone())
    }

    /// `worktree.list` (a read, 02.06).
    pub async fn worktree_list(&self, workspace: &str) -> Result<WorktreeListResult, ApiError> {
        let (a, info) = self.repo_of(workspace).await?;
        let all = repo::checkouts(&info.repo_key).await.map_err(|e| error::git(e.to_string()))?;
        Ok(WorktreeListResult {
            worktrees: all
                .iter()
                .map(|c| WorktreeEntry {
                    path: c.path.clone(),
                    branch: c.branch.clone(),
                    workspace_id: if c.usable() { self.workspace_showing(&a, &c.path, &all).map(Into::into) } else { None },
                    is_main: c.main,
                    is_linked: !c.main,
                    detached: c.detached,
                    bare: c.bare,
                    prunable: c.prunable,
                    // dirty, changes, last_commit_at: the source adds them.
                    ..Default::default()
                })
                .collect(),
        })
    }

    async fn worktree_create(&self, c: &WorktreeCreate) -> Result<WorkspaceCreated, ApiError> {
        let (_, info) = self.repo_of(c.workspace_id.as_str()).await?;
        let branch = c.branch.trim();
        if branch.is_empty() {
            return Err(error::invalid("a branch name is needed"));
        }
        let path = c.path.clone().unwrap_or_else(|| {
            self.worktree_root().join(&info.repo_name).join(repo::slug(branch)).to_string_lossy().into_owned()
        });
        // A branch that already has a checkout is the conflict to report,
        // whatever git would say first (with the default path it says the
        // folder exists).
        let all = repo::checkouts(&info.repo_key).await.map_err(|e| error::git(e.to_string()))?;
        if let Some(other) = all.iter().find(|x| x.usable() && x.branch.as_deref() == Some(branch)) {
            return Err(error::name_taken("branch", format!("branch {branch} is already checked out at {}", other.path)));
        }
        let exists = repo::branch_exists(&info.repo_key, branch).await.map_err(|e| error::git(e.to_string()))?;
        if exists && c.base.is_some() {
            return Err(error::name_taken("branch", format!("branch {branch} exists already")));
        }
        let base = c.base.clone().unwrap_or_else(|| "HEAD".into());
        let args: Vec<&str> = if exists {
            vec!["worktree", "add", &path, branch]
        } else {
            vec!["worktree", "add", "-b", branch, &path, &base]
        };
        let out = repo::git(Path::new(&info.checkout_path), &args, Duration::from_secs(600)).await.map_err(|e| error::git(e.to_string()))?;
        if !out.ok {
            if let Some(which) = repo::name_conflict(&out.stderr) {
                return Err(error::name_taken(which, out.stderr));
            }
            return Err(error::git(if out.stderr.is_empty() { "git worktree add failed".into() } else { out.stderr }));
        }
        // Unnamed unless asked: it follows its checkout folder.
        self.workspace_create(&path, c.label.as_deref()).await
    }

    async fn worktree_open(&self, c: &WorktreeOpen) -> Result<WorktreeOpened, ApiError> {
        if !c.is_valid() {
            return Err(error::invalid("worktree.open takes exactly one of path and branch"));
        }
        let (a, info) = self.repo_of(c.workspace_id.as_str()).await?;
        let all = repo::checkouts(&info.repo_key).await.map_err(|e| error::git(e.to_string()))?;
        let found = all.iter().find(|x| match (&c.path, &c.branch) {
            (Some(p), _) => x.path == p.trim_end_matches('/'),
            (_, Some(b)) => x.branch.as_deref() == Some(b.as_str()),
            _ => false,
        });
        let Some(found) = found else {
            return Err(error::invalid("no such worktree of this repository"));
        };
        if !found.usable() {
            return Err(error::invalid("a bare or prunable worktree cannot be opened"));
        }
        if let Some(w) = self.workspace_showing(&a, &found.path, &all) {
            return Ok(WorktreeOpened { workspace_id: w.into(), already_open: true });
        }
        let created = self.workspace_create(&found.path, None).await?;
        Ok(WorktreeOpened { workspace_id: created.workspace_id, already_open: false })
    }

    /// `worktree.remove`: the workspace's own checkout, or (`path`) any
    /// linked checkout of the workspace's repository, open or not; the
    /// workspace showing it, if any, is closed first.
    async fn worktree_remove(&self, workspace: &str, path: Option<&str>, force: bool) -> Result<(), ApiError> {
        self.require_writable()?;
        let (a, info) = self.repo_of(workspace).await?;
        let (checkout, showing) = match path {
            None => {
                if !info.is_linked_worktree {
                    return Err(error::not_supported("this is the repository's main checkout, not a worktree"));
                }
                (info.checkout_path.clone(), Some(workspace.to_owned()))
            }
            Some(p) => {
                let p = p.trim_end_matches('/');
                let all = repo::checkouts(&info.repo_key).await.map_err(|e| error::git(e.to_string()))?;
                let Some(c) = all.iter().find(|c| c.path == p) else {
                    return Err(error::invalid(format!("{p} is not a worktree of this repository")));
                };
                if c.main {
                    return Err(error::not_supported("this is the repository's main checkout, not a worktree"));
                }
                let showing = if c.usable() { self.workspace_showing(&a, &c.path, &all) } else { None };
                (c.path.clone(), showing)
            }
        };
        // A prunable checkout (its folder is gone) has nothing to lose, and
        // git removes its record without --force.
        let present = Path::new(&checkout).is_dir();
        let dirty = present && repo::is_dirty(&checkout).await.map_err(|e| error::git(e.to_string()))?;
        if dirty && !force {
            return Err(ApiError::new(
                ApiErrorCode::WorktreeDirty,
                format!("{checkout} has uncommitted changes"),
                Retry::UserAction,
            ));
        }
        // Terminals first: a shell in the folder keeps it busy.
        if let Some(w) = &showing {
            self.workspace_close(w, &TerminalDisposition::End).await?;
        }
        let submodules = Path::new(&checkout).join(".gitmodules").exists();
        let mut args = vec!["worktree", "remove"];
        if force || dirty || submodules {
            args.push("--force");
        }
        args.push(&checkout);
        let out = repo::git(Path::new(&info.repo_key), &args, Duration::from_secs(600)).await.map_err(|e| error::git(e.to_string()))?;
        if !out.ok {
            return Err(error::git(if out.stderr.is_empty() { "git worktree remove failed".into() } else { out.stderr }));
        }
        Ok(())
    }
}

/// The worktree group `id` leads: it is the only main checkout of its
/// repository among the workspaces, and linked worktrees of that repository
/// are open; the parent first, then the members in order (Herdr's rule,
/// upstream client/shell/sidebar.rs `workspace_close_is_group`; the herdr-core
/// document keeps no group of its own).
pub fn group_block(a: &Arrangement, id: &str) -> Option<Vec<String>> {
    let parent = a.workspace(id)?;
    let key = &parent.repo.as_ref().filter(|r| !r.is_linked_worktree)?.repo_key;
    let mut block = vec![parent.id.clone()];
    for w in &a.workspaces {
        if w.id == parent.id {
            continue;
        }
        match w.repo.as_ref().filter(|r| &r.repo_key == key) {
            None => {}
            Some(r) if !r.is_linked_worktree => return None,
            Some(_) => block.push(w.id.clone()),
        }
    }
    (block.len() > 1).then_some(block)
}

/// A terminal a command may place: on this machine, live, in no pane.
fn unplaced_live(a: &Arrangement, address: &str) -> Result<(), ApiError> {
    let info = a.terminals.get(address).ok_or_else(|| error::conflict(format!("no terminal {address:?} on this machine")))?;
    if info.lifecycle != crate::arrange::Lifecycle::Live {
        return Err(error::invalid(format!("terminal {address} has finished")));
    }
    if a.pane_of(address).is_some() {
        return Err(error::invalid(format!("terminal {address} is already in a pane")));
    }
    Ok(())
}

fn ignore_gone(r: Result<(), ApiError>) -> Result<(), ApiError> {
    match r {
        Err(e) if matches!(error::backend_kind(&e), Some("finished" | "not_found")) => Ok(()),
        r => r,
    }
}

/// A close whose target the reconcile already removed (its terminals ended)
/// has nothing left to do.
fn tolerate_gone(r: EditResult<()>) -> EditResult<()> {
    match r {
        Err(EditError::NotFound(_)) => Ok(()),
        r => r,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree;
    use herdr_app_doc::Node;

    /// Tab t1: p1 | (p2 over p3); tab t2: p4 | p5.
    fn before() -> Value {
        let p = |id: &str| json!({"id": id, "type": "block", "content": {"terminal": format!("a-{id}")}});
        json!({"spaces": [{"id": "s1", "name": "", "folder": "/Users/example", "tabs": [
            {"id": "t1", "name": "", "root": {"id": "t1", "type": "row", "children": [
                {"id": "p1", "type": "block", "content": {"terminal": "a-p1"}, "size": {"weight": 0.5}},
                {"id": "c1", "type": "column", "size": {"weight": 0.5}, "children": [p("p2"), p("p3")]}]}},
            {"id": "t2", "name": "", "root": {"id": "t2", "type": "row", "children": [p("p4"), p("p5")]}}]}]})
    }

    fn shape(n: &Node) -> String {
        if tree::is_container(n) {
            format!("{}[{}]", n.kind, n.children().iter().map(shape).collect::<Vec<_>>().join(", "))
        } else {
            tree::id(n).to_owned()
        }
    }

    fn outline(d: &Document) -> Vec<String> {
        d.spaces()
            .iter()
            .flat_map(edit::tabs)
            .map(|t| format!("{}: {}", t.id.as_deref().unwrap_or(""), t.root.as_ref().map(shape).unwrap_or_default()))
            .collect()
    }

    #[test]
    fn seen_is_written_only_to_raise_it_and_where_it_is_missing() {
        // Missing: written, at turn 0 too (a missing label is not 0).
        assert_eq!(seen_to_write(None, 0).as_deref(), Some("0"));
        assert_eq!(seen_to_write(None, 4).as_deref(), Some("4"));
        // Lower: raised.
        assert_eq!(seen_to_write(Some("2"), 4).as_deref(), Some("4"));
        // This turn or later (another client's): left alone.
        assert_eq!(seen_to_write(Some("4"), 4), None);
        assert_eq!(seen_to_write(Some("6"), 4), None);
        // Not a number: as missing.
        assert_eq!(seen_turn(Some("x")), None);
        assert_eq!(seen_to_write(Some("x"), 3).as_deref(), Some("3"));
    }

    /// `pane.move` into a tab as `pane_move` writes it: the protocol input,
    /// then the document edit.
    fn moved(input: Value) -> Result<Document, ApiError> {
        let Some(ManagementCommand::PaneMove(c)) = ManagementCommand::parse("pane.move", &input).unwrap() else { panic!("{input}") };
        let PaneDestination::Tab { tab_id, beside_pane_id, direction } = &c.destination else { panic!("{input}") };
        let dest = tab_destination(tab_id, beside_pane_id.as_ref(), direction.as_ref())?;
        let mut doc: Document = serde_json::from_value(before()).unwrap();
        edit::move_pane(&mut doc, c.pane_id.as_str(), &dest, "sx").map_err(error::edit)?;
        Ok(doc)
    }

    fn beside(pane: &str, tab: &str, target: &str, direction: &str) -> Value {
        json!({"pane_id": pane, "destination": {"tab_id": tab, "beside_pane_id": target, "direction": direction}})
    }

    #[test]
    fn pane_move_lands_on_each_side_in_its_own_tab_and_in_another() {
        let other = "t2: row[p5]";
        let cases: &[(&str, Value, [&str; 2])] = &[
            // Another tab.
            ("other tab, right", beside("p4", "t1", "p1", "right"), ["t1: row[p1, p4, column[p2, p3]]", other]),
            ("other tab, left", beside("p4", "t1", "p1", "left"), ["t1: row[p4, p1, column[p2, p3]]", other]),
            ("other tab, down", beside("p4", "t1", "p2", "down"), ["t1: row[p1, column[p2, p4, p3]]", other]),
            ("other tab, up", beside("p4", "t1", "p2", "up"), ["t1: row[p1, column[p4, p2, p3]]", other]),
            ("other tab, below across the axis", beside("p4", "t1", "p1", "down"), ["t1: row[column[p1, p4], column[p2, p3]]", other]),
            ("other tab, above across the axis", beside("p4", "t1", "p1", "up"), ["t1: row[column[p4, p1], column[p2, p3]]", other]),
            ("other tab, left across the axis", beside("p4", "t1", "p3", "left"), ["t1: row[p1, column[p2, row[p4, p3]]]", other]),
            // The pane's own tab.
            ("same tab, right", beside("p2", "t1", "p1", "right"), ["t1: row[p1, p2, p3]", "t2: row[p4, p5]"]),
            ("same tab, left", beside("p3", "t1", "p1", "left"), ["t1: row[p3, p1, p2]", "t2: row[p4, p5]"]),
            ("same tab, down", beside("p1", "t1", "p2", "down"), ["t1: row[column[p2, p1, p3]]", "t2: row[p4, p5]"]),
            ("same tab, up", beside("p1", "t1", "p3", "up"), ["t1: row[column[p2, p1, p3]]", "t2: row[p4, p5]"]),
            ("same tab, left in a row", beside("p5", "t2", "p4", "left"), ["t1: row[p1, column[p2, p3]]", "t2: row[p5, p4]"]),
            // Already there: the structure stays as it was.
            ("own sibling, down", beside("p3", "t1", "p2", "down"), ["t1: row[p1, column[p2, p3]]", "t2: row[p4, p5]"]),
            ("own sibling, up", beside("p2", "t1", "p3", "up"), ["t1: row[p1, column[p2, p3]]", "t2: row[p4, p5]"]),
            ("own sibling, right", beside("p5", "t2", "p4", "right"), ["t1: row[p1, column[p2, p3]]", "t2: row[p4, p5]"]),
            ("own sibling, left", beside("p4", "t2", "p5", "left"), ["t1: row[p1, column[p2, p3]]", "t2: row[p4, p5]"]),
        ];
        for (name, input, after) in cases {
            let d = moved(input.clone()).unwrap_or_else(|e| panic!("{name}: {e:?}"));
            assert_eq!(outline(&d), after, "{name}");
        }
    }

    #[test]
    fn a_pane_moved_left_takes_the_first_half_of_the_target_place() {
        let d = moved(beside("p4", "t1", "p1", "left")).unwrap();
        let v = serde_json::to_value(&d).unwrap();
        let row = &v["spaces"][0]["tabs"][0]["root"]["children"];
        assert_eq!((row[0]["id"].as_str(), row[0]["size"]["weight"].as_f64()), (Some("p4"), Some(0.25)));
        assert_eq!((row[1]["id"].as_str(), row[1]["size"]["weight"].as_f64()), (Some("p1"), Some(0.25)));
        assert_eq!(row[2]["size"]["weight"].as_f64(), Some(0.5));
        assert_eq!(row[0]["content"]["terminal"], "a-p4", "the whole node moves");
    }

    #[test]
    fn directions_pane_move_and_pane_split_refuse() {
        fn code<T>(r: Result<T, ApiError>) -> Option<String> {
            r.err().map(|e| e.code.as_str().to_owned())
        }
        assert_eq!(code(moved(beside("p4", "t1", "p1", "diagonal"))), Some("invalid_input".into()));
        assert_eq!(code(moved(beside("p1", "t1", "p1", "left"))), Some("invalid_input".into()), "beside itself");
        for d in ["left", "up", "diagonal"] {
            assert_eq!(code(split_axis(&PaneDirection::from(d))), Some("invalid_input".into()), "pane.split {d}");
        }
        assert_eq!(split_axis(&PaneDirection::Right).unwrap(), Axis::Row);
        assert_eq!(split_axis(&PaneDirection::Down).unwrap(), Axis::Column);
    }

    #[test]
    fn capability_list_names_the_direct_moves_and_swaps() {
        let caps = capabilities(&DocKind::Understood);
        for c in ["pane.move:same_tab", "pane.move:left_up", "pane.move:other_workspace", "pane.swap:cross_tab"] {
            assert!(caps.iter().any(|x| x == c), "{c}");
        }
        assert!(!caps.iter().any(|x| x.contains(":composed_")), "herdr-core composes nothing");
        let read_only = capabilities(&DocKind::NotUnderstood("x".into()));
        assert!(!read_only.iter().any(|x| x.starts_with("pane.move") || x.starts_with("pane.swap")));
    }

    #[test]
    fn a_new_tab_takes_an_existing_terminal_while_the_document_can_be_written() {
        for doc in [DocKind::Understood, DocKind::Missing] {
            let caps = capabilities(&doc);
            assert!(caps.iter().any(|x| x == "tab.create:existing"), "{doc:?}");
            assert!(caps.iter().any(|x| x == "pane.split:existing"), "{doc:?}");
        }
        let read_only = capabilities(&DocKind::NotUnderstood("x".into()));
        assert!(!read_only.iter().any(|x| x == "tab.create:existing"));
        assert!(read_only.iter().any(|x| x == "tab.create"));
    }
}
