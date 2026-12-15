//! Native ↔ public ID translation at the backend boundary.
//!
//! Forward (native → public) is pure derivation ([`IdDeriver`]). Backward
//! (public → native, for command inputs) uses a [`Reverse`] index built from
//! the runtime's latest native snapshot: derivation is one-way, and the index
//! is an in-memory projection of the current snapshot, never persisted.

use crate::backend::NativeSnapshot;
use crate::ids::{IdDeriver, IdKind};
use std::collections::HashMap;
use yahui_protocol::catalog::{Pane, PaneContent, PaneLayout, Tab, Terminal, Workspace};
use yahui_protocol::command::{
    ManagementCommand as M, ManagementResult as R, PaneDestination, SplitTerminal, WorktreeEntry,
};
use yahui_protocol::{Revision, RuntimeId};

/// A runtime's entities with public IDs (revisions still unset: `"0"`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Mapped {
    pub workspaces: Vec<Workspace>,
    pub tabs: Vec<Tab>,
    pub panes: Vec<Pane>,
    pub terminals: Vec<Terminal>,
}

/// Public → native for the entities of one runtime's latest snapshot.
#[derive(Debug, Clone, Default)]
pub struct Reverse {
    map: HashMap<(IdKind, String), String>,
}

impl Reverse {
    pub fn native(&self, kind: IdKind, public: &str) -> Option<&str> {
        self.map.get(&(kind, public.to_owned())).map(String::as_str)
    }
    fn add(&mut self, kind: IdKind, public: &str, native: &str) {
        self.map
            .insert((kind, public.to_owned()), native.to_owned());
    }
}

/// A public ID in a command that the runtime's current catalog does not hold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unresolved {
    pub kind: IdKind,
    pub id: String,
}

fn zero() -> Revision {
    Revision::from(0)
}

/// Derives public IDs for a native snapshot and builds its reverse index.
pub fn map_snapshot(d: &IdDeriver, rt: &RuntimeId, s: NativeSnapshot) -> (Mapped, Reverse) {
    let mut rev = Reverse::default();
    let ws = |n: &str| d.workspace_id(rt, n);
    let tab = |n: &str| d.tab_id(rt, n);
    let pane = |n: &str| d.pane_id(rt, n);
    let term = |n: &str| d.terminal_id(rt, n);

    let workspaces = s
        .workspaces
        .into_iter()
        .map(|mut w| {
            let id = ws(w.id.as_str());
            rev.add(IdKind::Workspace, id.as_str(), w.id.as_str());
            w.id = id;
            w.runtime_id = rt.clone();
            w.active_tab_id = w.active_tab_id.map(|t| tab(t.as_str()));
            if let Some(g) = &mut w.worktree_group {
                g.parent_workspace_id = ws(g.parent_workspace_id.as_str());
                for m in &mut g.member_workspace_ids {
                    *m = ws(m.as_str());
                }
            }
            w.revision = zero();
            w
        })
        .collect();
    let tabs = s
        .tabs
        .into_iter()
        .map(|mut t| {
            let id = tab(t.id.as_str());
            rev.add(IdKind::Tab, id.as_str(), t.id.as_str());
            t.id = id;
            t.workspace_id = ws(t.workspace_id.as_str());
            t.pane_ids = t.pane_ids.iter().map(|p| pane(p.as_str())).collect();
            t.zoomed_pane_id = t.zoomed_pane_id.map(|p| pane(p.as_str()));
            t.layout = t.layout.map(|l| map_layout(&pane, l));
            t.revision = zero();
            t
        })
        .collect();
    let panes = s
        .panes
        .into_iter()
        .map(|mut p| {
            let id = pane(p.id.as_str());
            rev.add(IdKind::Pane, id.as_str(), p.id.as_str());
            p.id = id;
            p.runtime_id = rt.clone();
            p.workspace_id = ws(p.workspace_id.as_str());
            p.tab_id = tab(p.tab_id.as_str());
            if let PaneContent::Terminal { terminal_id } = &mut p.content {
                *terminal_id = term(terminal_id.as_str());
            }
            p.revision = zero();
            p
        })
        .collect();
    let terminals = s
        .terminals
        .into_iter()
        .map(|mut t| {
            let id = term(t.id.as_str());
            rev.add(IdKind::Terminal, id.as_str(), t.id.as_str());
            t.id = id;
            t.runtime_id = rt.clone();
            t.parent_terminal_id = t.parent_terminal_id.map(|p| term(p.as_str()));
            t.revision = zero();
            t
        })
        .collect();
    (
        Mapped {
            workspaces,
            tabs,
            panes,
            terminals,
        },
        rev,
    )
}

fn map_layout(pane: &impl Fn(&str) -> yahui_protocol::PaneId, l: PaneLayout) -> PaneLayout {
    match l {
        PaneLayout::Pane { pane_id } => PaneLayout::Pane {
            pane_id: pane(pane_id.as_str()),
        },
        PaneLayout::Split {
            axis,
            ratio,
            first,
            second,
        } => PaneLayout::Split {
            axis,
            ratio,
            first: Box::new(map_layout(pane, *first)),
            second: Box::new(map_layout(pane, *second)),
        },
    }
}

/// Rewrites every ID field of a command with `f`.
fn rewrite_command(
    cmd: &mut M,
    f: &mut impl FnMut(IdKind, &str) -> Result<String, Unresolved>,
) -> Result<(), Unresolved> {
    use IdKind::{Pane as P, Tab as T, Terminal as Te, Workspace as W};
    let mut tr = |kind: IdKind, s: &mut String| -> Result<(), Unresolved> {
        *s = f(kind, s)?;
        Ok(())
    };
    match cmd {
        M::WorkspaceCreate(_) => {}
        M::WorkspaceRename(c) => tr(W, &mut c.workspace_id.0)?,
        M::WorkspaceMove(c) => {
            tr(W, &mut c.workspace_id.0)?;
            if let Some(b) = &mut c.before_workspace_id {
                tr(W, &mut b.0)?;
            }
        }
        M::WorkspaceClose(c) => tr(W, &mut c.workspace_id.0)?,
        M::TabCreate(c) => tr(W, &mut c.workspace_id.0)?,
        M::TabRename(c) => tr(T, &mut c.tab_id.0)?,
        M::TabMove(c) => {
            tr(T, &mut c.tab_id.0)?;
            if let Some(b) = &mut c.before_tab_id {
                tr(T, &mut b.0)?;
            }
        }
        M::TabClose(c) => tr(T, &mut c.tab_id.0)?,
        M::PaneSplit(c) => {
            tr(P, &mut c.pane_id.0)?;
            if let SplitTerminal::Existing { terminal_id } = &mut c.terminal {
                tr(Te, &mut terminal_id.0)?;
            }
        }
        M::PaneClose(c) => tr(P, &mut c.pane_id.0)?,
        M::PaneRename(c) => tr(P, &mut c.pane_id.0)?,
        M::PaneMove(c) => {
            tr(P, &mut c.pane_id.0)?;
            match &mut c.destination {
                PaneDestination::Tab {
                    tab_id,
                    beside_pane_id,
                    ..
                } => {
                    tr(T, &mut tab_id.0)?;
                    if let Some(b) = beside_pane_id {
                        tr(P, &mut b.0)?;
                    }
                }
                PaneDestination::NewTab { new_tab_in } => tr(W, &mut new_tab_in.0)?,
                PaneDestination::NewWorkspace { .. } => {}
            }
        }
        M::PaneSwap(c) => {
            tr(P, &mut c.pane_id.0)?;
            tr(P, &mut c.with_pane_id.0)?;
        }
        M::PaneZoom(c) => tr(P, &mut c.pane_id.0)?,
        M::LayoutSetRatio(c) => tr(T, &mut c.tab_id.0)?,
        M::TerminalCreate(c) => {
            if let Some(pl) = &mut c.placement {
                tr(W, &mut pl.workspace_id.0)?;
                if let Some(t) = &mut pl.tab_id {
                    tr(T, &mut t.0)?;
                }
            }
        }
        M::TerminalEnd(c) | M::TerminalRemove(c) | M::TerminalUnplace(c) => {
            tr(Te, &mut c.terminal_id.0)?
        }
        M::WorktreeCreate(c) => tr(W, &mut c.workspace_id.0)?,
        M::WorktreeOpen(c) => tr(W, &mut c.workspace_id.0)?,
        M::WorktreeRemove(c) => tr(W, &mut c.workspace_id.0)?,
        M::AgentLaunch(c) => tr(Te, &mut c.terminal_id.0)?,
        M::LaunchAnswer(c) => tr(Te, &mut c.terminal_id.0)?,
        M::LaunchSend(c) => tr(Te, &mut c.terminal_id.0)?,
        M::TabMute(c) => tr(T, &mut c.tab_id.0)?,
        M::TerminalMute(c) => tr(Te, &mut c.terminal_id.0)?,
    }
    Ok(())
}

/// Public → native for a command addressed to one runtime.
pub fn command_to_native(mut cmd: M, rev: &Reverse) -> Result<M, Unresolved> {
    rewrite_command(&mut cmd, &mut |kind, id| {
        rev.native(kind, id).map(str::to_owned).ok_or(Unresolved {
            kind,
            id: id.to_owned(),
        })
    })?;
    Ok(cmd)
}

/// Native → public for a command (used by tests and the fake's control channel).
pub fn command_to_public(mut cmd: M, d: &IdDeriver, rt: &RuntimeId) -> M {
    rewrite_command(&mut cmd, &mut |kind, id| Ok(d.entity_id(kind, rt, id)))
        .expect("derivation never fails");
    cmd
}

/// Native → public for a command result.
pub fn result_to_public(r: R, d: &IdDeriver, rt: &RuntimeId) -> R {
    let ws = |s: &mut String| *s = d.entity_id(IdKind::Workspace, rt, s);
    let tab = |s: &mut String| *s = d.entity_id(IdKind::Tab, rt, s);
    let pane = |s: &mut String| *s = d.entity_id(IdKind::Pane, rt, s);
    let term = |s: &mut String| *s = d.entity_id(IdKind::Terminal, rt, s);
    let mut r = r;
    match &mut r {
        R::WorkspaceCreated(c) | R::WorktreeCreated(c) => {
            ws(&mut c.workspace_id.0);
            tab(&mut c.tab_id.0);
            pane(&mut c.pane_id.0);
            term(&mut c.terminal_id.0);
        }
        R::TabCreated(c) => {
            tab(&mut c.tab_id.0);
            pane(&mut c.pane_id.0);
            term(&mut c.terminal_id.0);
        }
        R::PaneSplit(c) => {
            pane(&mut c.pane_id.0);
            term(&mut c.terminal_id.0);
        }
        R::PaneMoved(c) => pane(&mut c.pane_id.0),
        R::TerminalCreated(c) => term(&mut c.terminal_id.0),
        R::WorktreeOpened(c) => ws(&mut c.workspace_id.0),
        R::LaunchAnswered(_) | R::Empty => {}
    }
    r
}

/// Native → public for `worktree.list` entries.
pub fn worktrees_to_public(
    entries: Vec<WorktreeEntry>,
    d: &IdDeriver,
    rt: &RuntimeId,
) -> Vec<WorktreeEntry> {
    entries
        .into_iter()
        .map(|mut e| {
            e.workspace_id = e.workspace_id.map(|w| d.workspace_id(rt, w.as_str()));
            e
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use yahui_protocol::MachineId;

    #[test]
    fn command_round_trip_through_reverse_index() {
        let d = IdDeriver::new(&[7; 32], MachineId::from("m_x"));
        let rt = d.runtime_id("fake", "main");
        let native = M::parse(
            "pane.move",
            &json!({"pane_id": "p1", "destination": {"tab_id": "t2", "beside_pane_id": "p3"}}),
        )
        .unwrap()
        .unwrap();
        let public = command_to_public(native.clone(), &d, &rt);
        assert_ne!(public, native);
        let mut rev = Reverse::default();
        for (k, n) in [
            (IdKind::Pane, "p1"),
            (IdKind::Tab, "t2"),
            (IdKind::Pane, "p3"),
        ] {
            rev.add(k, &d.entity_id(k, &rt, n), n);
        }
        assert_eq!(command_to_native(public.clone(), &rev).unwrap(), native);
        // A public ID the index does not hold is reported, not guessed.
        let partial = Reverse::default();
        let err = command_to_native(public, &partial).unwrap_err();
        assert_eq!(err.kind, IdKind::Pane);
    }

    #[test]
    fn launch_commands_translate_only_their_terminal() {
        let d = IdDeriver::new(&[7; 32], MachineId::from("m_x"));
        let rt = d.runtime_id("fake", "main");
        let mut rev = Reverse::default();
        rev.add(IdKind::Terminal, &d.entity_id(IdKind::Terminal, &rt, "w1-t1"), "w1-t1");
        for (kind, input) in [
            ("agent.launch", json!({"terminal_id": "w1-t1", "agent": "claude", "yolo": true})),
            ("launch.answer", json!({"terminal_id": "w1-t1", "launch_id": "ln-1", "request_id": "rq_1", "option_id": "o1"})),
            ("launch.send", json!({"terminal_id": "w1-t1", "launch_id": "ln-1", "text": "hi"})),
        ] {
            let native = M::parse(kind, &input).unwrap().unwrap();
            let public = command_to_public(native.clone(), &d, &rt);
            let mut expected = input.clone();
            expected["terminal_id"] = json!(d.entity_id(IdKind::Terminal, &rt, "w1-t1"));
            assert_eq!(public.input(), expected, "{kind}: only the terminal id is public");
            assert_eq!(command_to_native(public, &rev).unwrap(), native, "{kind}");
        }
    }

    #[test]
    fn mute_commands_translate_their_object() {
        let d = IdDeriver::new(&[7; 32], MachineId::from("m_x"));
        let rt = d.runtime_id("fake", "main");
        let mut rev = Reverse::default();
        for (kind, field, k, native_id) in [
            ("tab.mute", "tab_id", IdKind::Tab, "w1-t2"),
            ("terminal.mute", "terminal_id", IdKind::Terminal, "w1-t1"),
        ] {
            rev.add(k, &d.entity_id(k, &rt, native_id), native_id);
            let input = json!({field: native_id, "muted": true});
            let native = M::parse(kind, &input).unwrap().unwrap();
            let public = command_to_public(native.clone(), &d, &rt);
            let mut expected = input.clone();
            expected[field] = json!(d.entity_id(k, &rt, native_id));
            assert_eq!(public.input(), expected, "{kind}");
            assert_eq!(command_to_native(public, &rev).unwrap(), native, "{kind}");
        }
    }
}
