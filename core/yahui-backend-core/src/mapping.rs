//! Pure translations: hc-backend's [`Arrangement`] → the runtime's catalog
//! with native IDs, and hc-backend's errors → Yahui error codes. No I/O, so
//! everything here is unit-tested with arrangements built by
//! `hc_backend::arrange()` (see `tests.rs`).
//!
//! Native IDs: workspace = space id, tab = tab id, pane = layout block id of
//! the `herdr-app` document (or the fixed ids hc-backend synthesizes for
//! label adoption: `p-<address>`, `tb-<address>`), terminal = core address
//! (`t7`). A terminal pane also carries that address as `extra.native_id`:
//! the public IDs are derived one way, and a client forms the pane's
//! address from it.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use hc_backend::arrange::{
    arrange, Arrangement, Context, Lifecycle as HcLifecycle, Origin, PaneContent as HcContent,
    SplitTree, StatusInfo, TerminalInfo,
};
use hc_backend::document::{DocKind, DocState};
use hc_backend::tree::Axis as HcAxis;
use herdr_app_doc::Document;
use serde_json::{json, Map, Value};
use yahui_protocol::catalog::{
    AgentInfo, Axis, IdentifiedBy, Lifecycle, Pane, PaneContent, PaneLayout, StatusSource, Tab,
    Terminal, TerminalStatus, TranscriptState, Workspace, WorktreeInfo, WriteGate,
};
use yahui_protocol::{ApiError, ApiErrorCode, Retry};
use yahui_source::backend::NativeSnapshot;

/// The last observed status of a terminal and when it was first seen in
/// this form, so `observed_at` does not move on every refresh.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusObs {
    pub state: String,
    pub reason: Option<String>,
    pub observed_at: String,
}

/// Status observations per terminal address.
pub type Statuses = HashMap<String, StatusObs>;

/// Updates the observations from the arrangement's terminals: an entry
/// keeps its `observed_at` while `(state, reason)` is unchanged and gets
/// `now` when it changes; terminals without a status are dropped.
pub fn observe_statuses(prev: &mut Statuses, a: &Arrangement, now: &str) {
    let mut seen = BTreeSet::new();
    for t in a.terminals.values() {
        let Some(s) = &t.status else { continue };
        seen.insert(t.address.clone());
        let keep = prev
            .get(&t.address)
            .is_some_and(|o| o.state == s.state && o.reason == s.reason);
        if !keep {
            prev.insert(
                t.address.clone(),
                StatusObs {
                    state: s.state.clone(),
                    reason: s.reason.clone(),
                    observed_at: now.to_owned(),
                },
            );
        }
    }
    prev.retain(|k, _| seen.contains(k));
}

/// The binding before the source resolved one (the source's binder
/// replaces it for terminals with an agent).
fn chat_binding_unavailable(agent: bool) -> yahui_protocol::agent::ChatBinding {
    yahui_protocol::agent::ChatBinding::unavailable(0.into(), if agent { "resolving" } else { "no_agent" })
}

fn origin_word(o: Origin) -> &'static str {
    match o {
        Origin::Document => "document",
        Origin::Labels => "labels",
    }
}

/// The smallest share a catalog ratio gives a side (the precision
/// `layout.set_ratio` keeps).
const MIN_SHARE: f64 = 0.001;

/// A ratio the catalog accepts (inside (0, 1)). A side that weighs nothing
/// (ratio 0 or 1: it has no size) gets the smallest share,
/// so it is drawn as small as the geometry allows, never as half. Not a
/// number: even.
fn ratio(r: f64) -> f64 {
    if r.is_nan() {
        0.5
    } else {
        r.clamp(MIN_SHARE, 1.0 - MIN_SHARE)
    }
}

fn layout_of(t: &SplitTree) -> PaneLayout {
    match t {
        SplitTree::Pane(id) => PaneLayout::leaf(id.clone()),
        SplitTree::Split {
            axis,
            ratio: r,
            first,
            second,
            continues,
        } => PaneLayout::split(
            match axis {
                HcAxis::Row => Axis::Horizontal,
                HcAxis::Column => Axis::Vertical,
            },
            ratio(*r),
            layout_of(first),
            layout_of(second),
        )
        .continuing(*continues),
    }
}

/// What the catalog's `other` pane type is for a non-terminal pane: the mod
/// name for a mod panel, else the content kind (`tab`, `agent`, `unknown`).
fn other_type(kind: &str, name: Option<&String>) -> String {
    match (kind, name) {
        ("mod", Some(n)) if !n.is_empty() => n.clone(),
        _ => kind.to_owned(),
    }
}

/// The published state of a terminal's status. Where the terminal carries
/// `herdr.seen`, a state that does not need the
/// user and is not working is `done` while `turn` is past the last turn a
/// person looked at, else `idle`: "seen" is shared by every client of the
/// core. Without the label, the core's own state.
fn shown_state(state: &str, labels: &BTreeMap<String, String>, turn: u64) -> String {
    let seen = labels.get(hc_backend::commands::SEEN_LABEL).map(String::as_str);
    match (state, hc_backend::commands::seen_turn(seen)) {
        ("blocked" | "error" | "working", _) | (_, None) => state.to_owned(),
        (_, Some(seen)) if turn > seen => "done".to_owned(),
        _ => "idle".to_owned(),
    }
}

fn status_of(s: &StatusInfo, obs: Option<&StatusObs>, labels: &BTreeMap<String, String>, turn: u64) -> TerminalStatus {
    let observed_at = obs
        .filter(|o| o.state == s.state && o.reason == s.reason)
        .map(|o| o.observed_at.clone())
        .unwrap_or_default();
    let mut extra = Map::new();
    if !s.app.is_empty() {
        extra.insert("app".into(), s.app.clone().into());
    }
    if !s.message.is_empty() {
        extra.insert("message".into(), s.message.clone().into());
    }
    if !s.title.is_empty() {
        extra.insert("title".into(), s.title.clone().into());
    }
    if let Some(p) = s.progress {
        extra.insert("progress".into(), p.into());
    }
    TerminalStatus {
        state: shown_state(&s.state, labels, turn),
        reason: s.reason.clone(),
        source: StatusSource::ProgramReported,
        observed_at,
        extra,
    }
}

fn terminal_of(t: &TerminalInfo, statuses: &Statuses) -> Terminal {
    let mut extra = Map::new();
    // A parent on another machine (`mac/t3`) cannot be named with this
    // runtime's IDs: kept here, verbatim.
    let parent = match &t.parent {
        Some(p) if hc_backend::terminals::is_local(p) => Some(p.clone().into()),
        Some(p) => {
            extra.insert("remote_parent".into(), p.clone().into());
            None
        }
        None => None,
    };
    if !t.labels.is_empty() {
        extra.insert("labels".into(), json!(t.labels));
    }
    let live_cwd = t
        .foreground_cwd
        .clone()
        .filter(|c| !c.is_empty())
        .unwrap_or_else(|| t.cwd.clone());
    if live_cwd != t.cwd && !t.cwd.is_empty() {
        extra.insert("start_cwd".into(), t.cwd.clone().into());
    }
    if let Some(f) = t.foreground_name.as_ref().filter(|f| !f.is_empty()) {
        extra.insert("foreground".into(), f.clone().into());
    }
    if let Some(r) = &t.reason {
        extra.insert("end_reason".into(), r.clone().into());
    }
    if let Some(c) = t.exit_code {
        extra.insert("exit_code".into(), c.into());
    }
    if t.keep {
        extra.insert("keep".into(), true.into());
    }
    if !t.records.is_empty() {
        let records: Map<String, Value> = t
            .records
            .iter()
            .map(|(id, s)| {
                (
                    id.clone(),
                    json!({"state": s.state, "reason": s.reason, "app": s.app}),
                )
            })
            .collect();
        extra.insert("records".into(), Value::Object(records));
    }
    let has_agent = t.status.as_ref().is_some_and(|s| !s.app.is_empty());
    let agent = t
        .status
        .as_ref()
        .filter(|s| !s.app.is_empty())
        .map(|s| AgentInfo {
            kind: s.app.clone(),
            name: None,
            identified_by: IdentifiedBy::SelfReported,
            extra: Map::new(),
        });
    Terminal {
        id: t.address.clone().into(),
        runtime_id: "".into(),
        lifecycle: match t.lifecycle {
            HcLifecycle::Live => Lifecycle::Live,
            HcLifecycle::Finished => Lifecycle::Finished,
        },
        parent_terminal_id: parent,
        cwd: (!live_cwd.is_empty()).then_some(live_cwd),
        title: (!t.title.is_empty()).then(|| t.title.clone()),
        name: t.name.clone().filter(|n| !n.is_empty()),
        status: t
            .status
            .as_ref()
            .map(|s| status_of(s, statuses.get(&t.address), &t.labels, t.turn)),
        agent,
        active_conversation_id: None,
        chat_binding: chat_binding_unavailable(has_agent),
        write_gate: WriteGate::Free,
        conversation_title: None,
        transcript_state: TranscriptState::Unsupported,
        capabilities: Vec::new(),
        busy: t.busy,
        launch: None,
        muted: false,
        revision: 0.into(),
        extra,
    }
}

/// The arrangement to publish for a backend snapshot: hc-backend's own
/// while the document is understood; otherwise the same reconcile on an
/// empty document *with* its layout (the rows hc-backend would write
/// first), because a catalog tab with panes needs a layout.
/// `document` keeps the real state.
pub fn view(snap: &hc_backend::Snapshot, home: &str) -> Arrangement {
    let cx = Context {
        home: home.to_owned(),
        repos: snap.repos.clone(),
    };
    match &snap.document.state {
        DocState::Understood(_) => arrange(&snap.document.state, &snap.terminals, &cx),
        other => {
            let mut a = arrange(
                &DocState::Understood(Document::default()),
                &snap.terminals,
                &cx,
            );
            a.document = other.kind();
            a
        }
    }
}

/// The arrangement → the runtime's catalog, native IDs.
///
/// - `a` must carry layouts: while the document is missing or not
///   understood, the caller passes the arrangement computed as if the
///   document were empty (the fold hc-backend would write first), and
///   `doc` is the real document state.
/// - Every local terminal is listed, placed or not, live or finished.
/// - Tabs show the binary form of their tiling (`to_split_tree`); panes
///   outside it (floating, hidden, inactive stack children) are not catalog
///   panes and are counted in the tab's `untiled_panes`.
pub fn map_arrangement(a: &Arrangement, doc: &DocKind, statuses: &Statuses) -> NativeSnapshot {
    let mut out = NativeSnapshot::default();
    let from_doc = matches!(doc, DocKind::Understood);
    let mut seen_panes: BTreeSet<&str> = BTreeSet::new();
    for (wi, w) in a.workspaces.iter().enumerate() {
        let mut wextra = Map::new();
        wextra.insert("folder".into(), w.folder.clone().into());
        wextra.insert(
            "origin".into(),
            (if from_doc {
                origin_word(w.origin)
            } else {
                "labels"
            })
            .into(),
        );
        out.workspaces.push(Workspace {
            id: w.id.clone().into(),
            runtime_id: "".into(),
            label: w.display_name.clone(),
            order: wi as i64,
            active_tab_id: None,
            worktree: w.repo.as_ref().map(|r| WorktreeInfo {
                repo_key: r.repo_key.clone(),
                repo_name: r.repo_name.clone(),
                checkout_path: r.checkout_path.clone(),
                is_linked_worktree: r.is_linked_worktree,
                extra: Map::new(),
            }),
            branch: w.repo.as_ref().and_then(|r| r.branch.clone()),
            worktree_group: None,
            remote_url: None,
            shown_at: None,
            hue: None,
            root: (!w.place.is_empty()).then(|| w.place.clone()),
            revision: 0.into(),
            extra: wextra,
        });
        for (ti, t) in w.tabs.iter().enumerate() {
            let layout = t.layout.as_ref().map(|l| layout_of(&l.to_split_tree()));
            let tiled: Vec<String> = layout
                .as_ref()
                .map(|l| l.leaves().into_iter().map(|p| p.to_string()).collect())
                .unwrap_or_default();
            let tiled_set: BTreeSet<&str> = tiled.iter().map(String::as_str).collect();
            let mut untiled = Vec::new();
            for p in &t.panes {
                if !tiled_set.contains(p.id.as_str()) {
                    let content = match &p.content {
                        HcContent::Terminal { .. } => "terminal".to_owned(),
                        HcContent::Other { kind, name } => other_type(kind, name.as_ref()),
                    };
                    untiled.push(
                        json!({"floating": p.floating, "title": p.title, "content": content}),
                    );
                    continue;
                }
                // Within a tab hc-backend guarantees unique block ids, and
                // across tabs the document classification does (an
                // ambiguous document is not understood). Guard anyway: a
                // duplicate would make the whole snapshot invalid.
                if !seen_panes.insert(p.id.as_str()) {
                    tracing::warn!(pane = %p.id, "pane id shown twice; the second is left out");
                    continue;
                }
                let (content, pextra) = match &p.content {
                    // `native_id`: the terminal's own ID (`t2w`), the one
                    // herdr-core's CLI takes (`hc read t2w`) and the pane's
                    // address (`machine-a/t2w` from another machine). Only a
                    // terminal pane has one.
                    HcContent::Terminal { address } if a.terminals.contains_key(address) => (
                        PaneContent::Terminal {
                            terminal_id: address.clone().into(),
                        },
                        Map::from_iter([("native_id".to_owned(), Value::String(address.clone()))]),
                    ),
                    HcContent::Terminal { address } => {
                        // Not reachable from arrange (a pane whose terminal
                        // has no record is stale and dropped); kept valid.
                        let mut m = Map::new();
                        m.insert("content_kind".into(), "terminal".into());
                        m.insert("missing_terminal".into(), address.clone().into());
                        (
                            PaneContent::Other {
                                r#type: "terminal".into(),
                            },
                            m,
                        )
                    }
                    HcContent::Other { kind, name } => {
                        let mut m = Map::new();
                        m.insert("content_kind".into(), kind.clone().into());
                        if let Some(n) = name {
                            m.insert("content_name".into(), n.clone().into());
                        }
                        (
                            PaneContent::Other {
                                r#type: other_type(kind, name.as_ref()),
                            },
                            m,
                        )
                    }
                };
                out.panes.push(Pane {
                    id: p.id.clone().into(),
                    runtime_id: "".into(),
                    workspace_id: w.id.clone().into(),
                    tab_id: t.id.clone().into(),
                    title: p.title.clone().filter(|s| !s.is_empty()),
                    content,
                    revision: 0.into(),
                    extra: pextra,
                });
            }
            // A guarded duplicate leaves a leaf without its pane: drop the
            // layout's claim on it by rebuilding only when needed.
            let shown: Vec<String> = tiled
                .iter()
                .filter(|id| {
                    out.panes
                        .iter()
                        .any(|p| p.id.as_str() == id.as_str() && p.tab_id.as_str() == t.id)
                })
                .cloned()
                .collect();
            let (layout, pane_ids) = if shown.len() == tiled.len() {
                (layout, tiled)
            } else {
                let l = layout.and_then(|l| prune(l, &shown));
                let ids = l
                    .as_ref()
                    .map(|l| l.leaves().into_iter().map(|p| p.to_string()).collect())
                    .unwrap_or_default();
                (l, ids)
            };
            let mut textra = Map::new();
            textra.insert(
                "origin".into(),
                (if from_doc {
                    origin_word(t.origin)
                } else {
                    "labels"
                })
                .into(),
            );
            if !untiled.is_empty() {
                textra.insert("untiled_panes".into(), Value::Array(untiled));
            }
            out.tabs.push(Tab {
                id: t.id.clone().into(),
                workspace_id: w.id.clone().into(),
                label: t.display_name.clone(),
                order: ti as i64,
                pane_ids: pane_ids.into_iter().map(Into::into).collect(),
                layout,
                // herdr-core has no zoom (clients maximize locally).
                zoomed_pane_id: None,
                muted: false,
                revision: 0.into(),
                extra: textra,
            });
        }
    }
    for t in a.terminals.values() {
        out.terminals.push(terminal_of(t, statuses));
    }
    // One space closes at a time; groups close whole only on
    // request.
    yahui_source::worktrees::annotate_groups(&mut out.workspaces, false);
    out
}

/// Removes leaves not in `keep`; a split left with one side gives way to it
/// (that side continues the line only where both did).
fn prune(l: PaneLayout, keep: &[String]) -> Option<PaneLayout> {
    match l {
        PaneLayout::Pane { pane_id } => keep
            .iter()
            .any(|k| k == pane_id.as_str())
            .then_some(PaneLayout::Pane { pane_id }),
        PaneLayout::Split {
            axis,
            ratio,
            first,
            second,
            continues,
        } => match (prune(*first, keep), prune(*second, keep)) {
            (Some(a), Some(b)) => Some(PaneLayout::split(axis, ratio, a, b).continuing(continues)),
            (Some(a), None) | (None, Some(a)) => {
                let own = matches!(a, PaneLayout::Split { continues: true, .. });
                Some(a.continuing(continues && own))
            }
            (None, None) => None,
        },
    }
}

/// The document state as a word (logs, workspace/tab `origin`).
pub fn document_word(doc: &DocKind) -> &'static str {
    match doc {
        DocKind::Missing => "missing",
        DocKind::Understood => "understood",
        DocKind::NotUnderstood(_) => "not_understood",
    }
}

// ---------------------------------------------------------------------------
// Errors

pub fn target_stale(msg: impl Into<String>) -> ApiError {
    ApiError::new(ApiErrorCode::TargetStale, msg, Retry::AfterResync)
}

pub fn offline(msg: impl Into<String>) -> ApiError {
    ApiError::new(ApiErrorCode::RuntimeOffline, msg, Retry::Safe)
}

/// hc-backend's errors → Yahui's codes. hc-backend already
/// uses Yahui's codes for its own failures; the herdr-core error kinds it
/// passes through (`details.backend_kind`) are mapped here. The original
/// kind stays in `details.backend_kind`.
pub fn map_error(e: ApiError) -> ApiError {
    let kind = hc_backend::error::backend_kind(&e).map(str::to_owned);
    let code = e.code.as_str().to_owned();
    let (code, retry) = match kind.as_deref().unwrap_or(code.as_str()) {
        // The object is gone (a terminal removed meanwhile).
        "not_found" => (ApiErrorCode::TargetStale, Retry::AfterResync),
        // `terminal.rm` of a live terminal, `kill` of a finished one, a
        // name or folder the core refuses.
        "live" | "finished" | "invalid_params" | "usage" | "spawn_failed" | "blocked" => {
            (ApiErrorCode::Unknown("invalid_input".into()), Retry::Never)
        }
        "unavailable" | "spawn_pending" => (ApiErrorCode::RuntimeOffline, Retry::Safe),
        "conflict" => (ApiErrorCode::LayoutConflict, Retry::AfterResync),
        _ => return e,
    };
    let mut out = ApiError::new(code, e.message, retry);
    out.details = e.details;
    out
}

#[cfg(test)]
mod tests;
