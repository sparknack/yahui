//! Management commands (02.06) translated to Herdr JSON API calls.
//!
//! Every command is checked against a fresh `session.snapshot` taken just
//! before it runs: objects it names must exist there *by their exact native
//! ID* (Herdr also resolves old pane IDs through move aliases and numeric
//! fallbacks, which must not redirect a Yahui command to another object),
//! and positions (`insert_index`, the focused pane of a tab) are computed
//! from it. Every call passes `focus: false`; the Herdr focus side effects
//! that remain are those Herdr itself attaches to the operation (e.g.
//! `pane.swap` focuses the swapped pane).

use herdr_client::wire::api::schema::{
    LayoutSetSplitRatioParams, PaneInfo, PaneMoveDestination, PaneMoveReason, PaneSplitParams,
    PaneSwapParams, PaneSwapReason, PaneZoomMode, PaneZoomParams, PaneZoomReason, ResponseResult,
    SessionSnapshot, SplitDirection, TabCreateParams, TabInfo, WorkspaceCreateParams,
    WorktreeCreateParams, WorktreeOpenParams, WorktreeRemoveParams,
};
use herdr_client::ApiClient;
use yahui_protocol::command::{
    ManagementCommand as M, ManagementResult as R, PaneDestination, PaneMoved, PaneSplitResult,
    SplitTerminal, TabCreated, TerminalCreated, TerminalDisposition, WorkspaceCreated,
    WorktreeOpened,
};
use yahui_protocol::{ApiError, ApiErrorCode, Retry};

use crate::mapping::{
    check_ratio, insert_index, invalid_input, map_transport_error, not_supported, split_direction,
    split_path, target_stale,
};

/// `trust_repository` for Herdr's worktree API: never set. It makes Herdr
/// run git with `-c safe.directory=<repo>`, overriding git's protection
/// against repositories owned by another user; a remote Yahui client must
/// not be able to switch that off.
pub const TRUST_REPOSITORY: bool = false;

fn ws(s: &SessionSnapshot, id: &str) -> Result<usize, ApiError> {
    s.workspaces
        .iter()
        .position(|w| w.workspace_id == id)
        .ok_or_else(|| target_stale(format!("no workspace {id}")))
}

fn tab<'a>(s: &'a SessionSnapshot, id: &str) -> Result<&'a TabInfo, ApiError> {
    s.tabs
        .iter()
        .find(|t| t.tab_id == id)
        .ok_or_else(|| target_stale(format!("no tab {id}")))
}

fn pane<'a>(s: &'a SessionSnapshot, id: &str) -> Result<&'a PaneInfo, ApiError> {
    s.panes
        .iter()
        .find(|p| p.pane_id == id)
        .ok_or_else(|| target_stale(format!("no pane {id}")))
}

fn pane_of_terminal<'a>(s: &'a SessionSnapshot, id: &str) -> Result<&'a PaneInfo, ApiError> {
    s.panes
        .iter()
        .find(|p| p.terminal_id == id)
        .ok_or_else(|| target_stale(format!("no terminal {id}")))
}

/// The pane a new pane is split from when a command names only a tab:
/// the tab's focused pane (what Herdr itself splits), else its last pane.
fn split_anchor(s: &SessionSnapshot, tab_id: &str) -> Result<String, ApiError> {
    if let Some(l) = s.layouts.iter().find(|l| l.tab_id == tab_id) {
        if s.panes.iter().any(|p| p.pane_id == l.focused_pane_id) {
            return Ok(l.focused_pane_id.clone());
        }
    }
    s.panes
        .iter()
        .rev()
        .find(|p| p.tab_id == tab_id)
        .map(|p| p.pane_id.clone())
        .ok_or_else(|| target_stale(format!("tab {tab_id} has no pane")))
}

/// The worktree group `id` leads (parent first, then its linked members in
/// Herdr's order), by Herdr's own rule (`yahui_source::worktrees::group_of`,
/// upstream client/shell/sidebar.rs `workspace_close_is_group`).
pub fn group_block(s: &SessionSnapshot, id: &str) -> Option<Vec<String>> {
    let parent = s.workspaces.iter().find(|w| w.workspace_id == id)?;
    let key = &parent.worktree.as_ref().filter(|t| !t.is_linked_worktree)?.repo_key;
    let mut block = vec![parent.workspace_id.clone()];
    for w in &s.workspaces {
        if w.workspace_id == parent.workspace_id {
            continue;
        }
        match w.worktree.as_ref().filter(|t| &t.repo_key == key) {
            None => {}
            Some(t) if !t.is_linked_worktree => return None,
            Some(_) => block.push(w.workspace_id.clone()),
        }
    }
    (block.len() > 1).then_some(block)
}

fn keep_unsupported(what: &str) -> ApiError {
    not_supported(format!(
        "Herdr ends the terminals when it closes a {what}; \"keep\" is not supported"
    ))
}

fn unexpected(what: &str, got: &ResponseResult) -> ApiError {
    ApiError::new(
        ApiErrorCode::OutcomeUnknown,
        format!("unexpected herdr result for {what}: {got:?}"),
        Retry::Never,
    )
}

/// Runs one command (native IDs) against Herdr. `s` is a snapshot taken
/// just before.
pub async fn run(api: &ApiClient, s: &SessionSnapshot, cmd: M) -> Result<R, ApiError> {
    let h = |e: herdr_client::ApiError| map_transport_error(&e);
    match cmd {
        M::WorkspaceCreate(c) => {
            let (w, t, p) = api
                .workspace_create(WorkspaceCreateParams {
                    source_workspace_id: None,
                    cwd: Some(c.folder),
                    focus: false,
                    label: c.label.filter(|l| !l.is_empty()),
                    env: Default::default(),
                })
                .await
                .map_err(h)?;
            Ok(R::WorkspaceCreated(WorkspaceCreated {
                workspace_id: w.workspace_id.into(),
                tab_id: t.tab_id.into(),
                pane_id: p.pane_id.into(),
                terminal_id: p.terminal_id.into(),
            }))
        }
        M::WorkspaceRename(c) => {
            ws(s, c.workspace_id.as_str())?;
            api.workspace_rename(c.workspace_id.as_str(), &c.label)
                .await
                .map_err(h)?;
            Ok(R::Empty)
        }
        M::WorkspaceMove(c) => {
            ws(s, c.workspace_id.as_str())?;
            if c.before_workspace_id.as_ref() == Some(&c.workspace_id) {
                return Ok(R::Empty);
            }
            if let Some(b) = &c.before_workspace_id {
                ws(s, b.as_str())?;
            }
            // A group moves as one block, as Herdr's own client drags it
            // (`workspace.move_block`, upstream client/shell/mouse.rs).
            if let Some(block) = c
                .group
                .filter(|g| *g)
                .and_then(|_| group_block(s, c.workspace_id.as_str()))
            {
                if c
                    .before_workspace_id
                    .as_ref()
                    .is_some_and(|b| block.iter().any(|m| m == b.as_str()))
                {
                    return Err(invalid_input(
                        "before_workspace_id is a member of the moved group",
                    ));
                }
                api.workspace_move_block(
                    block,
                    c.before_workspace_id.as_ref().map(|b| b.as_str().to_owned()),
                )
                .await
                .map_err(h)?;
                return Ok(R::Empty);
            }
            let order: Vec<&str> = s
                .workspaces
                .iter()
                .map(|w| w.workspace_id.as_str())
                .collect();
            let at = insert_index(&order, c.before_workspace_id.as_ref().map(|b| b.as_str()))
                .ok_or_else(|| {
                    target_stale(format!(
                        "no workspace {}",
                        c.before_workspace_id.as_ref().map_or("", |b| b.as_str())
                    ))
                })?;
            api.workspace_move(c.workspace_id.as_str(), at)
                .await
                .map_err(h)?;
            Ok(R::Empty)
        }
        M::WorkspaceClose(c) => {
            if c.terminals != TerminalDisposition::End {
                return Err(keep_unsupported("workspace"));
            }
            ws(s, c.workspace_id.as_str())?;
            // Herdr closes a group's main workspace only with its linked
            // worktrees (`workspace_group_close_required` otherwise); its
            // own client sends `close_group` exactly for a group parent
            // (upstream client/shell/overlay_input.rs `request_workspace_close`).
            let is_parent = group_block(s, c.workspace_id.as_str()).is_some();
            if is_parent && c.group == Some(false) {
                return Err(ApiError::new(
                    ApiErrorCode::GroupCloseRequired,
                    "Herdr closes a worktree group's main workspace only together with its linked worktrees",
                    Retry::Never,
                ));
            }
            api.workspace_close_with(c.workspace_id.as_str(), is_parent)
                .await
                .map_err(h)?;
            Ok(R::Empty)
        }
        M::TabCreate(c) => {
            ws(s, c.workspace_id.as_str())?;
            let (t, p) = api
                .tab_create(TabCreateParams {
                    workspace_id: Some(c.workspace_id.as_str().to_owned()),
                    cwd: c.folder,
                    focus: false,
                    label: c.label.filter(|l| !l.is_empty()),
                    env: Default::default(),
                })
                .await
                .map_err(h)?;
            Ok(R::TabCreated(TabCreated {
                tab_id: t.tab_id.into(),
                pane_id: p.pane_id.into(),
                terminal_id: p.terminal_id.into(),
            }))
        }
        M::TabRename(c) => {
            tab(s, c.tab_id.as_str())?;
            api.tab_rename(c.tab_id.as_str(), &c.label)
                .await
                .map_err(h)?;
            Ok(R::Empty)
        }
        M::TabMove(c) => {
            let t = tab(s, c.tab_id.as_str())?;
            if c.before_tab_id.as_ref() == Some(&c.tab_id) {
                return Ok(R::Empty);
            }
            if let Some(b) = &c.before_tab_id {
                let bt = tab(s, b.as_str())?;
                if bt.workspace_id != t.workspace_id {
                    return Err(invalid_input(
                        "tab.move cannot move a tab to another workspace",
                    ));
                }
            }
            let order: Vec<&str> = s
                .tabs
                .iter()
                .filter(|x| x.workspace_id == t.workspace_id)
                .map(|x| x.tab_id.as_str())
                .collect();
            let at = insert_index(&order, c.before_tab_id.as_ref().map(|b| b.as_str()))
                .expect("checked above");
            api.tab_move(c.tab_id.as_str(), at).await.map_err(h)?;
            Ok(R::Empty)
        }
        M::TabClose(c) => {
            if c.terminals != TerminalDisposition::End {
                return Err(keep_unsupported("tab"));
            }
            tab(s, c.tab_id.as_str())?;
            api.tab_close(c.tab_id.as_str()).await.map_err(h)?;
            Ok(R::Empty)
        }
        M::PaneSplit(c) => {
            let (folder, argv) = match c.terminal {
                SplitTerminal::Existing { .. } => {
                    return Err(not_supported(
                        "Herdr has no unplaced terminals; pane.split:existing is not supported",
                    ))
                }
                SplitTerminal::New { folder, argv } => (folder, argv),
            };
            if argv.as_ref().is_some_and(|a| !a.is_empty()) {
                return Err(not_supported(
                    "Herdr's pane.split starts the default shell; argv is not supported",
                ));
            }
            let direction = split_direction(&c.direction)?;
            let ratio = c.ratio.map(check_ratio).transpose()?;
            pane(s, c.pane_id.as_str())?;
            let p = api
                .pane_split(PaneSplitParams {
                    workspace_id: None,
                    target_pane_id: Some(c.pane_id.as_str().to_owned()),
                    direction,
                    ratio,
                    cwd: folder,
                    focus: false,
                    right_click: Default::default(),
                    env: Default::default(),
                })
                .await
                .map_err(h)?;
            Ok(R::PaneSplit(PaneSplitResult {
                pane_id: p.pane_id.into(),
                terminal_id: p.terminal_id.into(),
            }))
        }
        M::PaneClose(c) => {
            if c.terminal != TerminalDisposition::End {
                return Err(keep_unsupported("pane"));
            }
            pane(s, c.pane_id.as_str())?;
            api.pane_close(c.pane_id.as_str()).await.map_err(h)?;
            Ok(R::Empty)
        }
        M::PaneRename(c) => {
            pane(s, c.pane_id.as_str())?;
            let label = (!c.title.is_empty()).then_some(c.title.as_str());
            api.pane_rename(c.pane_id.as_str(), label)
                .await
                .map_err(h)?;
            Ok(R::Empty)
        }
        M::PaneMove(c) => {
            let src = pane(s, c.pane_id.as_str())?;
            let destination = match &c.destination {
                PaneDestination::Tab {
                    tab_id,
                    beside_pane_id,
                    direction,
                } => {
                    tab(s, tab_id.as_str())?;
                    if src.tab_id == tab_id.as_str() {
                        return Err(not_supported(
                            "Herdr cannot move a pane within its own tab (pane.move reports same_tab)",
                        ));
                    }
                    if let Some(b) = beside_pane_id {
                        let bp = pane(s, b.as_str())?;
                        if bp.tab_id != tab_id.as_str() {
                            return Err(invalid_input(
                                "beside_pane_id is not in the destination tab",
                            ));
                        }
                    }
                    let split = match direction {
                        Some(d) => split_direction(d)?,
                        None => SplitDirection::Right,
                    };
                    PaneMoveDestination::Tab {
                        tab_id: tab_id.as_str().to_owned(),
                        target_pane_id: beside_pane_id.as_ref().map(|b| b.as_str().to_owned()),
                        split,
                        ratio: None,
                    }
                }
                PaneDestination::NewTab { new_tab_in } => {
                    ws(s, new_tab_in.as_str())?;
                    PaneMoveDestination::NewTab {
                        workspace_id: Some(new_tab_in.as_str().to_owned()),
                        label: None,
                    }
                }
                PaneDestination::NewWorkspace { new_workspace } => {
                    if !new_workspace {
                        return Err(invalid_input("new_workspace must be true"));
                    }
                    PaneMoveDestination::NewWorkspace {
                        label: None,
                        tab_label: None,
                    }
                }
            };
            let r = api
                .pane_move(c.pane_id.as_str(), destination, false)
                .await
                .map_err(h)?;
            if !r.changed {
                return Err(match r.reason {
                    Some(PaneMoveReason::SameTab) => {
                        not_supported("Herdr cannot move a pane within its own tab")
                    }
                    Some(PaneMoveReason::ZoomedTab) => ApiError::new(
                        ApiErrorCode::LayoutConflict,
                        "a tab involved is zoomed; Herdr does not move panes into or out of a zoomed tab",
                        Retry::AfterResync,
                    ),
                    None => ApiError::new(
                        ApiErrorCode::LayoutConflict,
                        "Herdr did not move the pane",
                        Retry::AfterResync,
                    ),
                });
            }
            Ok(R::PaneMoved(PaneMoved {
                pane_id: r.pane.pane_id.clone().into(),
            }))
        }
        M::PaneSwap(c) => {
            let a = pane(s, c.pane_id.as_str())?;
            let b = pane(s, c.with_pane_id.as_str())?;
            if a.pane_id == b.pane_id {
                return Ok(R::Empty);
            }
            if a.tab_id != b.tab_id {
                return Err(not_supported(
                    "Herdr swaps panes only within one tab (pane.swap reports cross_tab)",
                ));
            }
            let r = api
                .pane_swap(PaneSwapParams {
                    pane_id: None,
                    direction: None,
                    source_pane_id: Some(c.pane_id.as_str().to_owned()),
                    target_pane_id: Some(c.with_pane_id.as_str().to_owned()),
                })
                .await
                .map_err(h)?;
            match (r.changed, r.reason) {
                (true, _) | (false, None) | (false, Some(PaneSwapReason::SamePane)) => Ok(R::Empty),
                (false, Some(PaneSwapReason::NotFound)) => Err(target_stale("pane not found")),
                (false, Some(PaneSwapReason::CrossTab)) => {
                    Err(not_supported("Herdr swaps panes only within one tab"))
                }
                (false, Some(PaneSwapReason::NoNeighbor)) => Err(ApiError::new(
                    ApiErrorCode::LayoutConflict,
                    "Herdr did not swap the panes",
                    Retry::AfterResync,
                )),
            }
        }
        M::PaneZoom(c) => {
            let p = pane(s, c.pane_id.as_str())?;
            let single = || {
                ApiError::new(
                    ApiErrorCode::LayoutConflict,
                    "Herdr zooms only a tab with more than one pane",
                    Retry::AfterResync,
                )
            };
            if s.panes.iter().filter(|q| q.tab_id == p.tab_id).count() < 2 {
                return Err(single());
            }
            let layout = s.layouts.iter().find(|l| l.tab_id == p.tab_id);
            let params = if c.zoomed {
                // `on` focuses the pane and zooms its tab: the zoom moves to
                // it when the tab is zoomed on another pane.
                PaneZoomParams {
                    pane_id: Some(p.pane_id.clone()),
                    mode: PaneZoomMode::On,
                }
            } else {
                if !layout.is_some_and(|l| l.zoomed) {
                    return Ok(R::Empty);
                }
                // Herdr focuses the pane it is given before unzooming: give
                // it the tab's focused pane (the zoomed one) so that focus
                // stays where it is.
                let anchor = layout
                    .map(|l| l.focused_pane_id.clone())
                    .filter(|f| {
                        s.panes
                            .iter()
                            .any(|q| &q.pane_id == f && q.tab_id == p.tab_id)
                    })
                    .unwrap_or_else(|| p.pane_id.clone());
                PaneZoomParams {
                    pane_id: Some(anchor),
                    mode: PaneZoomMode::Off,
                }
            };
            let r = api.pane_zoom(params).await.map_err(h)?;
            match r.reason {
                Some(PaneZoomReason::SinglePane) => Err(single()),
                _ => Ok(R::Empty),
            }
        }
        M::LayoutSetRatio(c) => {
            tab(s, c.tab_id.as_str())?;
            let ratio = check_ratio(c.ratio)?;
            let path = split_path(&c.path)?;
            api.layout_set_split_ratio(LayoutSetSplitRatioParams {
                tab_id: Some(c.tab_id.as_str().to_owned()),
                pane_id: None,
                path,
                ratio,
            })
            .await
            .map_err(h)?;
            Ok(R::Empty)
        }
        M::TerminalCreate(c) => {
            let Some(pl) = c.placement else {
                return Err(not_supported(
                    "Herdr has no unplaced terminals; terminal.create needs a placement",
                ));
            };
            if c.argv.as_ref().is_some_and(|a| !a.is_empty()) {
                return Err(not_supported(
                    "Herdr starts the default shell in new panes; argv is not supported",
                ));
            }
            ws(s, pl.workspace_id.as_str())?;
            let p = match &pl.tab_id {
                None => {
                    let (_, p) = api
                        .tab_create(TabCreateParams {
                            workspace_id: Some(pl.workspace_id.as_str().to_owned()),
                            cwd: c.folder.clone(),
                            focus: false,
                            label: None,
                            env: Default::default(),
                        })
                        .await
                        .map_err(h)?;
                    p
                }
                Some(t) => {
                    let ti = tab(s, t.as_str())?;
                    if ti.workspace_id != pl.workspace_id.as_str() {
                        return Err(invalid_input("tab is not in that workspace"));
                    }
                    let anchor = split_anchor(s, t.as_str())?;
                    api.pane_split(PaneSplitParams {
                        workspace_id: None,
                        target_pane_id: Some(anchor),
                        direction: SplitDirection::Right,
                        ratio: None,
                        cwd: c.folder.clone(),
                        focus: false,
                        right_click: Default::default(),
                        env: Default::default(),
                    })
                    .await
                    .map_err(h)?
                }
            };
            if let Some(name) = c.name.as_deref().filter(|n| !n.is_empty()) {
                // Herdr keeps a pane's manual label on its terminal.
                if let Err(e) = api.pane_rename(&p.pane_id, Some(name)).await {
                    tracing::warn!(pane = %p.pane_id, error = %e,
                        "terminal created but naming it failed");
                }
            }
            Ok(R::TerminalCreated(TerminalCreated {
                terminal_id: p.terminal_id.into(),
            }))
        }
        M::TerminalEnd(c) => {
            let p = pane_of_terminal(s, c.terminal_id.as_str())?;
            api.pane_close(&p.pane_id).await.map_err(h)?;
            Ok(R::Empty)
        }
        M::TerminalRemove(_) => Err(not_supported(
            "Herdr has no finished terminals; terminal.remove does not apply",
        )),
        M::TerminalUnplace(_) => Err(not_supported(
            "Herdr has no unplaced terminals; terminal.unplace is not supported",
        )),
        // The source runs launches (`Backend::launch_agent`, `launch_input`).
        M::AgentLaunch(_) | M::LaunchAnswer(_) | M::LaunchSend(_) => Err(not_supported(
            "agent launches are run by the source, not executed as commands",
        )),
        M::WorktreeCreate(c) => {
            ws(s, c.workspace_id.as_str())?;
            if c.branch.trim().is_empty() {
                return Err(invalid_input("branch is required"));
            }
            let branch = c.branch.clone();
            let r = api
                .worktree_create(WorktreeCreateParams {
                    workspace_id: Some(c.workspace_id.as_str().to_owned()),
                    cwd: None,
                    branch: Some(c.branch),
                    base: c.base,
                    path: c.path,
                    label: c.label.filter(|l| !l.is_empty()),
                    focus: false,
                    trust_repository: TRUST_REPOSITORY,
                })
                .await
                .map_err(h);
            // Git names the first conflict it meets (with Herdr's default
            // path, "folder exists"); a branch that already has a checkout
            // is the one to report (details.conflict).
            let r = match r {
                Err(mut e) if e.code == ApiErrorCode::NameTaken => {
                    if let Ok((_, list)) = api
                        .worktree_list(herdr_client::wire::api::schema::WorktreeListParams {
                            workspace_id: Some(c.workspace_id.as_str().to_owned()),
                            cwd: None,
                            trust_repository: TRUST_REPOSITORY,
                        })
                        .await
                    {
                        if list.iter().any(|w| {
                            !w.is_bare && !w.is_prunable && w.branch.as_deref() == Some(&branch)
                        }) {
                            let mut d = e.details.clone().unwrap_or_default();
                            d.insert("conflict".into(), "branch".into());
                            e = e.with_details(d);
                        }
                    }
                    return Err(e);
                }
                r => r?,
            };
            match r {
                ResponseResult::WorktreeCreated {
                    workspace,
                    tab,
                    root_pane,
                    ..
                } => Ok(R::WorktreeCreated(WorkspaceCreated {
                    workspace_id: workspace.workspace_id.into(),
                    tab_id: tab.tab_id.into(),
                    pane_id: root_pane.pane_id.into(),
                    terminal_id: root_pane.terminal_id.into(),
                })),
                other => Err(unexpected("worktree.create", &other)),
            }
        }
        M::WorktreeOpen(c) => {
            if !c.is_valid() {
                return Err(invalid_input("give exactly one of path or branch"));
            }
            ws(s, c.workspace_id.as_str())?;
            let r = api
                .worktree_open(WorktreeOpenParams {
                    workspace_id: Some(c.workspace_id.as_str().to_owned()),
                    cwd: None,
                    path: c.path,
                    branch: c.branch,
                    label: None,
                    focus: false,
                    trust_repository: TRUST_REPOSITORY,
                })
                .await
                .map_err(h)?;
            match r {
                ResponseResult::WorktreeOpened {
                    workspace,
                    already_open,
                    ..
                } => Ok(R::WorktreeOpened(WorktreeOpened {
                    workspace_id: workspace.workspace_id.into(),
                    already_open,
                })),
                other => Err(unexpected("worktree.open", &other)),
            }
        }
        M::WorktreeRemove(c) => {
            if c.path.is_some() {
                return Err(not_supported(
                    "Herdr removes only a linked worktree open as a workspace (worktree.remove takes a workspace_id)",
                ));
            }
            ws(s, c.workspace_id.as_str())?;
            api.worktree_remove(WorktreeRemoveParams {
                workspace_id: c.workspace_id.as_str().to_owned(),
                force: c.force,
                trust_repository: TRUST_REPOSITORY,
            })
            .await
            .map_err(h)?;
            Ok(R::Empty)
        }
    }
}
