//! Pure translations between Herdr's JSON API values and the Yahui catalog
//! and command model (native IDs on both sides). Nothing here does I/O, so
//! all of it is unit-tested with values built from the upstream types.

use std::collections::{BTreeSet, HashMap};

use herdr_client::wire::api::schema::{
    AgentStatus, LayoutNode, PaneInfo, PaneLayoutSnapshot, SessionSnapshot, SplitDirection,
};
use serde_json::{json, Map, Value};
use yahui_protocol::catalog::{
    AgentInfo, Axis, IdentifiedBy, Lifecycle, Pane, PaneContent, PaneLayout, RatioRange,
    StatusSource, Tab, Terminal, TerminalStatus, TranscriptState, Workspace, WorktreeInfo,
    WriteGate,
};
use yahui_protocol::command::{PaneDirection, SplitBranch};
use yahui_protocol::{ApiError, ApiErrorCode, Retry};
use yahui_source::backend::NativeSnapshot;

/// What a Herdr runtime supports (02.06 "后端映射", Herdr column), plus the
/// `worktree.list` read, terminal views (`terminal.view`, rendered mode),
/// typing into agents (`agent.input`: `agent.prompt`, `agent.send_keys`)
/// and starting them (`agent.launch` through `agent.start`, with the
/// source's `launch.answer` and `launch.send`).
/// The only option suffixes are the worktree-group ones (`workspace.close
/// {group}`, `workspace.move {group}` → `workspace.move_block`) and the
/// composed `pane.move` ones (Herdr itself places a moved pane only right of
/// or below a pane of another tab; the rest is several of its commands,
/// [`crate::commands::pane_move`]): Herdr cannot
/// keep terminals when closing, cannot place an existing terminal, has no
/// unplaced terminals (`terminal.remove` and `terminal.unplace` do not
/// apply), cannot remove a checkout that is not open (`worktree.remove:path`),
/// keeps an empty label as empty (no `*.rename:auto`) and swaps panes only
/// within one tab (no `pane.swap:cross_tab`).
pub const CAPABILITIES: &[&str] = &[
    "workspace.create",
    "workspace.rename",
    "workspace.move",
    "workspace.close",
    "workspace.close:group",
    "workspace.move:group",
    "tab.create",
    "tab.rename",
    "tab.move",
    "tab.close",
    "pane.split",
    "pane.close",
    "pane.rename",
    "pane.move",
    "pane.move:other_workspace",
    "pane.move:composed_left_up",
    "pane.move:composed_same_tab",
    "pane.move:composed_same_tab_left_up",
    "pane.swap",
    "pane.zoom",
    "layout.set_ratio",
    "terminal.create",
    "terminal.end",
    "worktree.create",
    "worktree.open",
    "worktree.remove",
    "worktree.list",
    yahui_source::backend::TERMINAL_VIEW_CAPABILITY,
    yahui_source::backend::AGENT_INPUT_CAPABILITY,
    yahui_source::backend::AGENT_PASTE_CAPABILITY,
    yahui_source::backend::LAUNCH_CAPABILITIES[0],
    yahui_source::backend::LAUNCH_CAPABILITIES[1],
    yahui_source::backend::LAUNCH_CAPABILITIES[2],
];

pub fn capabilities() -> Vec<String> {
    CAPABILITIES.iter().map(|s| (*s).to_owned()).collect()
}

// ---------------------------------------------------------------------------
// Snapshot mapping

/// The last observed status of a terminal, with the time it was first seen
/// in this form (so `observed_at` does not move on every refresh).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusObs {
    pub state: String,
    pub reason: Option<String>,
    pub observed_at: String,
}

/// Herdr's agent status word (`AgentStatus` serializes in snake_case).
pub fn status_word(s: &AgentStatus) -> String {
    match serde_json::to_value(s) {
        Ok(Value::String(w)) => w,
        _ => "unknown".to_owned(),
    }
}

/// `(state, reason)` of a pane's terminal: Herdr's agent status, and as
/// reason the state label Herdr carries for that state, when it has one.
pub fn pane_status(p: &PaneInfo) -> (String, Option<String>) {
    let state = status_word(&p.agent_status);
    let reason = p.state_labels.get(&state).cloned();
    (state, reason)
}

/// Updates the per-terminal status observations from a snapshot: an entry
/// keeps its `observed_at` while `(state, reason)` is unchanged and gets
/// `now` when it changes; terminals that are gone are dropped.
pub fn observe_statuses(prev: &mut HashMap<String, StatusObs>, snap: &SessionSnapshot, now: &str) {
    let mut seen = BTreeSet::new();
    for p in &snap.panes {
        seen.insert(p.terminal_id.clone());
        let (state, reason) = pane_status(p);
        let keep = prev
            .get(&p.terminal_id)
            .is_some_and(|o| o.state == state && o.reason == reason);
        if !keep {
            prev.insert(
                p.terminal_id.clone(),
                StatusObs {
                    state,
                    reason,
                    observed_at: now.to_owned(),
                },
            );
        }
    }
    prev.retain(|k, _| seen.contains(k));
}

/// Converts Herdr's float ratio (f32) to the catalog's f64, rounded to six
/// decimals so that `0.3f32` reads as `0.3`, and kept inside (0, 1).
pub fn ratio_to_catalog(r: f32) -> f64 {
    let v = ((r as f64) * 1e6).round() / 1e6;
    v.clamp(1e-6, 1.0 - 1e-6)
}

pub fn axis_of(d: &SplitDirection) -> Axis {
    match d {
        // A `right` split puts the children side by side.
        SplitDirection::Right => Axis::Horizontal,
        SplitDirection::Down => Axis::Vertical,
    }
}

/// A layout tree from `layout.export` as a catalog layout (native pane IDs).
/// `None` when a leaf has no pane ID.
pub fn layout_from_export(node: &LayoutNode) -> Option<PaneLayout> {
    match node {
        LayoutNode::Pane { pane } => Some(PaneLayout::leaf(pane.pane_id.clone()?)),
        LayoutNode::Split {
            direction,
            ratio,
            first,
            second,
        } => Some(PaneLayout::split(
            axis_of(direction),
            ratio_to_catalog(*ratio),
            layout_from_export(first)?,
            layout_from_export(second)?,
        )),
    }
}

/// The part of a snapshot's per-tab layout that identifies the tree shape:
/// pane rectangles and split directions/ratios, without focus. When it is
/// unchanged, a previously exported tree is still valid.
pub fn layout_signature(l: &PaneLayoutSnapshot) -> String {
    let panes: Vec<Value> = l
        .panes
        .iter()
        .map(|p| json!([p.pane_id, p.rect.x, p.rect.y, p.rect.width, p.rect.height]))
        .collect();
    let splits: Vec<Value> = l
        .splits
        .iter()
        .map(|s| {
            json!([
                s.id,
                s.direction,
                s.ratio,
                s.rect.x,
                s.rect.y,
                s.rect.width,
                s.rect.height
            ])
        })
        .collect();
    json!([l.zoomed, l.area.width, l.area.height, panes, splits]).to_string()
}

/// Pane IDs per tab, in snapshot order.
pub fn panes_by_tab(snap: &SessionSnapshot) -> HashMap<&str, Vec<&PaneInfo>> {
    let mut m: HashMap<&str, Vec<&PaneInfo>> = HashMap::new();
    for p in &snap.panes {
        m.entry(p.tab_id.as_str()).or_default().push(p);
    }
    m
}

/// Tabs whose layout cannot be derived from the snapshot alone (more than
/// one pane), i.e. those that need `layout.export`.
pub fn tabs_needing_export(snap: &SessionSnapshot) -> Vec<String> {
    let by_tab = panes_by_tab(snap);
    snap.tabs
        .iter()
        .filter(|t| by_tab.get(t.tab_id.as_str()).map_or(0, Vec::len) > 1)
        .map(|t| t.tab_id.clone())
        .collect()
}

/// Why a snapshot could not be mapped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MapError {
    /// A multi-pane tab has no exported layout.
    MissingLayout(String),
    /// The exported layout of a tab does not have exactly the snapshot's
    /// panes (the session changed between the two reads; read again).
    Inconsistent(String),
}

impl std::fmt::Display for MapError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MapError::MissingLayout(t) => write!(f, "no layout for tab {t}"),
            MapError::Inconsistent(t) => {
                write!(f, "layout of tab {t} does not match the snapshot's panes")
            }
        }
    }
}

/// Everything besides the session snapshot that the mapping needs.
#[derive(Debug, Default)]
pub struct MapInputs {
    /// Exported layout tree per multi-pane tab (native tab ID).
    pub layouts: HashMap<String, LayoutNode>,
    /// Branch per checkout path (`None`: unknown or detached).
    pub branches: HashMap<String, Option<String>>,
    /// Status observations per terminal (see [`observe_statuses`]).
    pub statuses: HashMap<String, StatusObs>,
}

/// The binding before the source resolved one (the source's binder
/// replaces it for terminals with an agent).
fn chat_binding_unavailable(agent: bool) -> yahui_protocol::agent::ChatBinding {
    yahui_protocol::agent::ChatBinding::unavailable(0.into(), if agent { "resolving" } else { "no_agent" })
}

/// The pane a zoomed tab shows: Herdr zooms the tab (`zoomed`) and draws
/// its focused pane alone (upstream `ui/panes.rs` `compute_pane_infos_for_tab`),
/// so the zoom follows focus. `None` for a tab that is not zoomed, has one
/// pane (Herdr does not zoom those, `PaneZoomNoopReason::SinglePane`) or
/// whose focused pane is not in its layout.
pub fn zoomed_pane(
    snap: &SessionSnapshot,
    tab_id: &str,
    pane_ids: &[yahui_protocol::PaneId],
) -> Option<yahui_protocol::PaneId> {
    let l = snap.layouts.iter().find(|l| l.tab_id == tab_id)?;
    if !l.zoomed || pane_ids.len() < 2 {
        return None;
    }
    pane_ids
        .iter()
        .find(|p| p.as_str() == l.focused_pane_id)
        .cloned()
}

/// A workspace's directory as Herdr determines it: the `cwd`
/// Herdr reports for the root pane of its first tab, the directory its
/// automatic label and Git identity follow (upstream `workspace.rs`
/// `resolved_identity_cwd_from`, `tab.rs` `cwd_for_pane`). Herdr's API does
/// not name a tab's root pane; it is the first pane of the tab's layout
/// unless a swap moved it (inferred). `tabs` are the mapped tabs, in
/// snapshot order (Herdr's tab order) with layout-ordered `pane_ids`.
fn workspace_dir(snap: &SessionSnapshot, tabs: &[Tab], workspace: &str) -> Option<String> {
    let first = tabs.iter().find(|t| t.workspace_id.as_str() == workspace)?;
    let root = first.pane_ids.first()?;
    snap.panes
        .iter()
        .find(|p| p.pane_id == root.as_str())?
        .cwd
        .clone()
        .filter(|c| !c.is_empty())
}

/// Herdr session snapshot (+ exported layouts) → the runtime's catalog with
/// native IDs.
pub fn map_snapshot(
    snap: &SessionSnapshot,
    inputs: &MapInputs,
) -> Result<NativeSnapshot, MapError> {
    let mut out = NativeSnapshot::default();
    let by_tab = panes_by_tab(snap);
    let tab_ids: BTreeSet<&str> = snap.tabs.iter().map(|t| t.tab_id.as_str()).collect();

    for (order, w) in snap.workspaces.iter().enumerate() {
        let worktree = w.worktree.as_ref().map(|wt| {
            let mut extra = Map::new();
            extra.insert("repo_root".into(), Value::String(wt.repo_root.clone()));
            WorktreeInfo {
                repo_key: wt.repo_key.clone(),
                repo_name: wt.repo_name.clone(),
                checkout_path: wt.checkout_path.clone(),
                is_linked_worktree: wt.is_linked_worktree,
                extra,
            }
        });
        let branch = w
            .worktree
            .as_ref()
            .and_then(|wt| inputs.branches.get(&wt.checkout_path).cloned().flatten());
        out.workspaces.push(Workspace {
            id: w.workspace_id.clone().into(),
            runtime_id: "".into(),
            label: w.label.clone(),
            order: order as i64,
            active_tab_id: tab_ids
                .contains(w.active_tab_id.as_str())
                .then(|| w.active_tab_id.clone().into()),
            worktree,
            branch,
            worktree_group: None,
            remote_url: None,
            shown_at: None,
            hue: None,
            root: None,
            revision: 0.into(),
            extra: native_id(&w.workspace_id),
        });
    }

    let mut tab_order: HashMap<&str, i64> = HashMap::new();
    for t in &snap.tabs {
        let n = tab_order.entry(t.workspace_id.as_str()).or_insert(0);
        let order = *n;
        *n += 1;
        let panes = by_tab.get(t.tab_id.as_str()).cloned().unwrap_or_default();
        let layout = match panes.len() {
            0 => None,
            1 => Some(PaneLayout::leaf(panes[0].pane_id.clone())),
            _ => {
                let node = inputs
                    .layouts
                    .get(&t.tab_id)
                    .ok_or_else(|| MapError::MissingLayout(t.tab_id.clone()))?;
                let l = layout_from_export(node)
                    .ok_or_else(|| MapError::Inconsistent(t.tab_id.clone()))?;
                let leaves: BTreeSet<&str> = l.leaves().into_iter().map(|p| p.as_str()).collect();
                let expect: BTreeSet<&str> = panes.iter().map(|p| p.pane_id.as_str()).collect();
                if leaves != expect || l.leaves().len() != panes.len() {
                    return Err(MapError::Inconsistent(t.tab_id.clone()));
                }
                Some(l)
            }
        };
        let pane_ids: Vec<yahui_protocol::PaneId> = layout
            .as_ref()
            .map(|l| l.leaves().into_iter().cloned().collect())
            .unwrap_or_default();
        let zoomed_pane_id = zoomed_pane(snap, &t.tab_id, &pane_ids);
        out.tabs.push(Tab {
            id: t.tab_id.clone().into(),
            workspace_id: t.workspace_id.clone().into(),
            label: t.label.clone(),
            order,
            pane_ids,
            layout,
            zoomed_pane_id,
            muted: false,
            revision: 0.into(),
            extra: native_id(&t.tab_id),
        });
    }

    for w in out.workspaces.iter_mut() {
        w.root = workspace_dir(snap, &out.tabs, w.id.as_str());
    }

    let agent_names: HashMap<&str, Option<&String>> = snap
        .agents
        .iter()
        .map(|a| (a.terminal_id.as_str(), a.name.as_ref()))
        .collect();
    for p in &snap.panes {
        out.panes.push(Pane {
            id: p.pane_id.clone().into(),
            runtime_id: "".into(),
            workspace_id: p.workspace_id.clone().into(),
            tab_id: p.tab_id.clone().into(),
            title: p.label.clone(),
            content: PaneContent::Terminal {
                terminal_id: p.terminal_id.clone().into(),
            },
            revision: 0.into(),
            extra: native_id(&p.pane_id),
        });
        let (state, reason) = pane_status(p);
        let observed_at = inputs
            .statuses
            .get(&p.terminal_id)
            .filter(|o| o.state == state && o.reason == reason)
            .map(|o| o.observed_at.clone())
            .unwrap_or_default();
        let mut extra = Map::new();
        if let Some(fg) = &p.foreground_cwd {
            extra.insert("foreground_cwd".into(), Value::String(fg.clone()));
        }
        out.terminals.push(Terminal {
            id: p.terminal_id.clone().into(),
            runtime_id: "".into(),
            // Herdr has no finished terminals: a pane exists while its
            // terminal does.
            lifecycle: Lifecycle::Live,
            parent_terminal_id: None,
            cwd: p.cwd.clone(),
            title: p
                .title
                .clone()
                .or_else(|| p.terminal_title_stripped.clone())
                .or_else(|| p.terminal_title.clone()),
            name: None,
            status: Some(TerminalStatus {
                state,
                reason,
                source: StatusSource::BackendDetected,
                observed_at,
                extra: Map::new(),
            }),
            agent: p.agent.as_ref().map(|kind| AgentInfo {
                kind: kind.clone(),
                name: agent_names
                    .get(p.terminal_id.as_str())
                    .copied()
                    .flatten()
                    .cloned()
                    .or_else(|| p.display_agent.clone()),
                identified_by: IdentifiedBy::Backend,
                extra: Map::new(),
            }),
            active_conversation_id: None,
            chat_binding: chat_binding_unavailable(p.agent.is_some()),
            write_gate: WriteGate::Free,
            conversation_title: None,
            transcript_state: TranscriptState::Unsupported,
            capabilities: Vec::new(),
            busy: None,
            launch: None,
            muted: false,
            revision: 0.into(),
            extra,
        });
    }
    // Herdr closes a group parent with its members.
    yahui_source::worktrees::annotate_groups(&mut out.workspaces, true);
    Ok(out)
}

/// `extra.native_id`: Herdr's own public ID of a workspace (`w1`), tab
/// (`w1:t2`) or pane (`w1:p3`), the IDs Herdr's CLI takes. The engine maps
/// only `id` fields, so this one reaches the client as Herdr wrote it: the
/// pane header's Copy Herdr Address is built from it.
fn native_id(id: &str) -> Map<String, Value> {
    let mut extra = Map::new();
    extra.insert("native_id".into(), Value::String(id.to_owned()));
    extra
}

// ---------------------------------------------------------------------------
// Command translation helpers

/// `before_*_id` → Herdr's `insert_index`. Herdr's `insert_index` is a
/// position in the list *before* the moved item is removed (upstream
/// `AppState::move_workspace`, `Workspace::move_tab`): the item lands before
/// the item currently at that index, and `len` means the end. `None` when
/// `before` is not in `order`.
pub fn insert_index(order: &[&str], before: Option<&str>) -> Option<usize> {
    match before {
        None => Some(order.len()),
        Some(b) => order.iter().position(|x| *x == b),
    }
}

/// A catalog layout path (`first`/`second` from the root) → Herdr's
/// `layout.set_split_ratio` path (`false` = first, `true` = second; upstream
/// `layout.rs` `set_ratio_at`).
pub fn split_path(path: &[SplitBranch]) -> Result<Vec<bool>, ApiError> {
    path.iter()
        .map(|b| match b {
            SplitBranch::First => Ok(false),
            SplitBranch::Second => Ok(true),
            SplitBranch::Unknown(w) => Err(invalid_input(format!("unknown path step {w:?}"))),
        })
        .collect()
}

/// `pane.split`'s direction: Herdr puts a new pane right of or below its
/// pane only.
pub fn split_direction(d: &PaneDirection) -> Result<SplitDirection, ApiError> {
    match d {
        PaneDirection::Right => Ok(SplitDirection::Right),
        PaneDirection::Down => Ok(SplitDirection::Down),
        PaneDirection::Left | PaneDirection::Up => Err(invalid_input(format!(
            "pane.split takes right or down, not {d}"
        ))),
        PaneDirection::Unknown(w) => Err(invalid_input(format!("unknown direction {w:?}"))),
    }
}

/// The side of `beside_pane_id` a moved pane lands on, as Herdr's split
/// direction and whether the pane comes first (left, up). Herdr places a
/// moved pane second (right of, below its target); first is that, then a
/// swap of the two.
pub fn move_side(d: &PaneDirection) -> Result<(SplitDirection, bool), ApiError> {
    match d {
        PaneDirection::Right => Ok((SplitDirection::Right, false)),
        PaneDirection::Down => Ok((SplitDirection::Down, false)),
        PaneDirection::Left => Ok((SplitDirection::Right, true)),
        PaneDirection::Up => Ok((SplitDirection::Down, true)),
        PaneDirection::Unknown(w) => Err(invalid_input(format!("unknown direction {w:?}"))),
    }
}

/// `details.placed` of a composed `pane.move` that stopped after it had
/// moved the pane (`layout_conflict`): where the pane is.
pub mod placed {
    /// Right of / below the target pane: the swap that would have put it
    /// left of / above did not happen.
    pub const RIGHT: &str = "right";
    pub const DOWN: &str = "down";
    /// Back in its own tab, where Herdr placed it (its old cell is gone).
    pub const OWN_TAB: &str = "own_tab";
    /// Alone in a new tab of its workspace.
    pub const NEW_TAB: &str = "new_tab";
}

/// A composed `pane.move` that moved the pane but not to where it was asked
/// (`place`, one of [`placed`]): `layout_conflict`, with what stopped it as
/// the message and its Herdr code kept.
pub fn partial_move(place: &str, why: &ApiError) -> ApiError {
    let at = match place {
        placed::RIGHT => "right of the target pane",
        placed::DOWN => "below the target pane",
        placed::OWN_TAB => "back in its tab, where Herdr placed it",
        _ => "alone in a new tab",
    };
    let mut d = why.details.clone().unwrap_or_default();
    d.insert("placed".into(), Value::String(place.to_owned()));
    ApiError::new(
        ApiErrorCode::LayoutConflict,
        format!("the pane was moved, but it is {at}: {}", why.message),
        Retry::AfterResync,
    )
    .with_details(d)
}

/// The ratios Herdr keeps for `layout.set_split_ratio` and `pane.split`
/// (`Runtime.ratio_range`): the server clamps to this range and reports
/// success.
pub const RATIO_RANGE: (f64, f64) = (0.1, 0.9);

pub fn ratio_range() -> RatioRange {
    RatioRange::new(RATIO_RANGE.0, RATIO_RANGE.1)
}

/// A ratio a command may carry: one Herdr keeps as it is ([`RATIO_RANGE`]),
/// so the catalog shows the ratio that was sent.
pub fn check_ratio(r: f64) -> Result<f32, ApiError> {
    if ratio_range().contains(r) {
        Ok(r as f32)
    } else {
        Err(invalid_input(format!(
            "ratio must be between {} and {}",
            RATIO_RANGE.0, RATIO_RANGE.1
        )))
    }
}

// ---------------------------------------------------------------------------
// Errors

pub fn invalid_input(msg: impl Into<String>) -> ApiError {
    ApiError::new(
        ApiErrorCode::Unknown("invalid_input".into()),
        msg,
        Retry::UserAction,
    )
}

pub fn not_supported(msg: impl Into<String>) -> ApiError {
    ApiError::new(ApiErrorCode::CommandNotSupported, msg, Retry::Never)
}

pub fn target_stale(msg: impl Into<String>) -> ApiError {
    ApiError::new(ApiErrorCode::TargetStale, msg, Retry::AfterResync)
}

fn with_herdr_code(e: ApiError, code: &str) -> ApiError {
    let mut d = e.details.clone().unwrap_or_default();
    d.insert("herdr_code".into(), Value::String(code.to_owned()));
    e.with_details(d)
}

/// Git's wording when a branch or checkout path is already in use
/// (`git worktree add`), which Herdr reports as `worktree_create_failed`.
fn is_name_conflict(message: &str) -> bool {
    let m = message.to_ascii_lowercase();
    m.contains("already exists")
        || m.contains("already checked out")
        || m.contains("already used by worktree")
        || m.contains("is a missing but already registered worktree")
}

/// Which name a `git worktree add` conflict is about: `"path"` when git
/// says the folder exists or is a registered worktree, else `"branch"`
/// (checked out or used by another worktree, or `-b` of an existing one).
pub fn name_conflict_kind(message: &str) -> &'static str {
    let m = message.to_ascii_lowercase();
    if m.contains("already checked out") || m.contains("already used by worktree") || m.contains("a branch named") {
        "branch"
    } else {
        "path"
    }
}

/// Herdr error code → Yahui business error. The Herdr code is kept in
/// `details.herdr_code`.
pub fn map_herdr_error(code: &str, message: &str) -> ApiError {
    let e = match code {
        // A named object is gone (or never existed in this runtime).
        "pane_not_found"
        | "tab_not_found"
        | "workspace_not_found"
        | "layout_not_found"
        | "target_pane_not_found"
        | "stale_pane_target"
        | "not_found" => target_stale(message),
        // The layout path no longer leads to a split: the arrangement changed.
        "split_not_found" => {
            ApiError::new(ApiErrorCode::LayoutConflict, message, Retry::AfterResync)
        }
        "dirty_worktree_requires_force" => {
            ApiError::new(ApiErrorCode::WorktreeDirty, message, Retry::UserAction)
        }
        "worktree_create_failed" if is_name_conflict(message) => {
            let mut d = Map::new();
            d.insert(
                "conflict".into(),
                Value::String(name_conflict_kind(message).into()),
            );
            ApiError::new(ApiErrorCode::NameTaken, message, Retry::UserAction).with_details(d)
        }
        // Closing (the last tab or pane of) a worktree group's main
        // workspace without the group (upstream app/api/workspaces.rs,
        // app/api/tabs.rs, app/api/panes.rs).
        "workspace_group_close_required" => ApiError::new(
            ApiErrorCode::GroupCloseRequired,
            message,
            Retry::Never,
        ),
        "confirmation_required" if message.contains("worktree group") => ApiError::new(
            ApiErrorCode::GroupCloseRequired,
            message,
            Retry::Never,
        ),
        "workspace_move_block_failed" => invalid_input(message),
        "invalid_request"
        | "invalid_params"
        | "invalid_ratio"
        | "invalid_pane_swap"
        | "invalid_layout"
        | "not_linked_worktree"
        | "worktree_not_found" => invalid_input(message),
        other => ApiError::new(
            ApiErrorCode::Unknown(other.to_owned()),
            message,
            Retry::Never,
        ),
    };
    with_herdr_code(e, code)
}

/// A JSON API call that failed below Herdr's error responses. A connection
/// that never opened means nothing was sent (`runtime_offline`); anything
/// later may have reached Herdr (`outcome_unknown`).
pub fn map_transport_error(e: &herdr_client::ApiError) -> ApiError {
    use herdr_client::ApiError as H;
    match e {
        H::Herdr { code, message } => map_herdr_error(code, message),
        H::Io(io)
            if matches!(
                io.kind(),
                std::io::ErrorKind::NotFound
                    | std::io::ErrorKind::ConnectionRefused
                    | std::io::ErrorKind::PermissionDenied
            ) =>
        {
            ApiError::new(
                ApiErrorCode::RuntimeOffline,
                format!("herdr is not reachable: {io}"),
                Retry::Safe,
            )
        }
        H::Protocol(m) => ApiError::new(
            ApiErrorCode::OutcomeUnknown,
            format!("unexpected herdr response: {m}"),
            Retry::Never,
        ),
        other => ApiError::new(
            ApiErrorCode::OutcomeUnknown,
            format!("herdr did not answer: {other}"),
            Retry::Never,
        ),
    }
}

/// A refusal of terminal input: nothing was typed; `reason` is the
/// capability reason (`error.details.reason`), the Herdr code is kept in
/// `details.herdr_code`.
pub fn input_refusal(code: ApiErrorCode, reason: &str, herdr_code: &str, message: &str) -> ApiError {
    let mut d = Map::new();
    d.insert("reason".into(), Value::String(reason.into()));
    if !herdr_code.is_empty() {
        d.insert("herdr_code".into(), Value::String(herdr_code.into()));
    }
    ApiError::new(code, message, Retry::UserAction).with_details(d)
}

/// The outcome of a failed `agent.prompt` / `agent.send_keys` call
/// (upstream src/app/api/agents.rs): Herdr's validation errors come before
/// anything is written to the pane and are refusals; anything else (a
/// failed or unanswered submission, a cut connection after the request was
/// sent) may have written to the pane and is `outcome_unknown`.
/// A failure after part of an input was written (the text of a prompt went,
/// its submit key did not): the outcome is unknown whatever Herdr said.
pub fn unknown_after_write(e: &herdr_client::ApiError) -> ApiError {
    ApiError::new(ApiErrorCode::OutcomeUnknown, format!("herdr did not confirm the submit key after the text: {e}"), Retry::Never)
}

pub fn map_input_error(e: &herdr_client::ApiError) -> ApiError {
    use herdr_client::ApiError as H;
    match e {
        H::Herdr { code, message } => match code.as_str() {
            "agent_blocked" => input_refusal(ApiErrorCode::AgentBlocked, "at_terminal_prompt", code, message),
            // Unknown agent, a launch still pending, or the pane's foreground
            // is no longer the agent.
            "agent_not_ready" => input_refusal(ApiErrorCode::CapabilityUnavailable, "not_ready", code, message),
            "agent_not_found" | "pane_not_found" | "not_found" => {
                input_refusal(ApiErrorCode::BindingChanged, "binding_changed", code, message)
            }
            "empty_agent_prompt" => input_refusal(ApiErrorCode::Unknown("invalid_input".into()), "empty_text", code, message),
            "invalid_key" => input_refusal(ApiErrorCode::CommandNotSupported, "not_supported", code, message),
            _ => {
                let mut d = Map::new();
                d.insert("herdr_code".into(), Value::String(code.clone()));
                ApiError::new(ApiErrorCode::OutcomeUnknown, format!("herdr: {message}"), Retry::Never).with_details(d)
            }
        },
        H::Io(io)
            if matches!(
                io.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused | std::io::ErrorKind::PermissionDenied
            ) =>
        {
            input_refusal(ApiErrorCode::RuntimeOffline, "offline", "", &format!("herdr is not reachable: {io}"))
        }
        other => ApiError::new(
            ApiErrorCode::OutcomeUnknown,
            format!("herdr did not confirm the input: {other}"),
            Retry::Never,
        ),
    }
}

/// Herdr's `agent.start` `kind` for a Yahui agent kind. Herdr types its
/// own executable for the kind; for each of these it is the executable the
/// adapter's launch definition names (the one the installed-agent probe
/// found), so the launch runs what the launcher offered.
pub fn herdr_kind(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "claude" => "claude",
        "codex" => "codex",
        "pi" => "pi",
        "omp" => "omp",
        "opencode" => "opencode",
        "agy" => "agy",
        _ => return None,
    })
}

/// The name Herdr gives the started agent: the agent kind, or the first of
/// `kind-2`, `kind-3`… no agent of the session is named (Herdr refuses a
/// name already in use).
pub fn agent_name(kind: &str, taken: &[&str]) -> String {
    (1..)
        .map(|n| if n == 1 { kind.to_owned() } else { format!("{kind}-{n}") })
        .find(|name| !taken.contains(&name.as_str()))
        .expect("an unbounded range has a free name")
}

/// The outcome of a failed `agent.start` (upstream src/app/agents.rs
/// `start_agent`) other than a taken name or a busy pane, which
/// [`crate::session::Session::launch_agent`] handles: Herdr validates
/// everything before it writes the command line, and a write it could not
/// queue is not written, so its own errors are refusals; anything else (a
/// cut connection after the request was sent, no answer) may have typed
/// it (`outcome_unknown`).
pub fn map_launch_error(e: &herdr_client::ApiError) -> ApiError {
    use herdr_client::ApiError as H;
    use yahui_protocol::agent::LaunchRefusal;
    let refused = |r: LaunchRefusal, code: &str, message: &str| input_refusal(r.code(), &r.word(), code, message);
    match e {
        H::Herdr { code, message } => match code.as_str() {
            // Not an idle shell, or the pane's input is taken (Herdr's input
            // guard, a full input queue).
            "agent_pane_busy" | "agent_start_input_failed" => refused(LaunchRefusal::TerminalBusy, code, message),
            "unsupported_agent_kind" => refused(LaunchRefusal::AgentUnknown, code, message),
            "agent_pane_not_found" | "agent_pane_unavailable" => with_herdr_code(target_stale(message.clone()), code),
            "invalid_agent_name" | "invalid_agent_argument" | "invalid_agent_timeout" | "agent_name_taken" => {
                input_refusal(ApiErrorCode::CommandNotSupported, "not_supported", code, message)
            }
            _ => {
                let mut d = Map::new();
                d.insert("herdr_code".into(), Value::String(code.clone()));
                ApiError::new(ApiErrorCode::OutcomeUnknown, format!("herdr: {message}"), Retry::Never).with_details(d)
            }
        },
        other => map_input_error(other),
    }
}

#[cfg(test)]
mod tests;
