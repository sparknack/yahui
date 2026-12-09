//! Which runtime a command (or a tab label scoped by session) means. Used by
//! `yahui cmd` / `yahui term` and by the FFI layer's generic submit.
//!
//! A machine may run several runtimes, and session names repeat across
//! backends (Herdr's and herdr-core's default session are both `default`).
//! A runtime is named by a *spec*:
//!
//! - its runtime id;
//! - `<backend>/<session>` (e.g. `herdr-core/default`);
//! - a session name, when only one runtime has it;
//! - a backend kind (`herdr`, `herdr-core`), when only one runtime has it.
//!
//! An ambiguous spec is an error that lists the candidates. Without a spec,
//! a command goes to the runtime that owns the entities named in the command's
//! input (`workspace_id`, `pane_id`, …); a command that names none (e.g.
//! `workspace.create`) needs a spec when more than one runtime supports it.

use serde_json::Value;
use yahui_protocol::catalog::{CatalogState, Runtime};
use yahui_protocol::command::{split_capability, ManagementCommand};
use yahui_protocol::RuntimeId;

fn name(r: &Runtime) -> String {
    format!("{}/{}", r.backend.as_str(), r.session_name)
}

fn list(rs: &[&Runtime]) -> String {
    rs.iter()
        .map(|r| format!("{} ({})", name(r), r.id))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The runtime a spec names.
pub fn find(state: &CatalogState, spec: &str) -> Result<Runtime, String> {
    let all: Vec<&Runtime> = state.runtimes().collect();
    if let Some(r) = all.iter().find(|r| r.id.as_str() == spec) {
        return Ok((*r).clone());
    }
    let tiers: [&dyn Fn(&Runtime) -> bool; 3] =
        [&|r| name(r) == spec, &|r| r.session_name == spec, &|r| {
            r.backend.as_str() == spec
        }];
    for tier in tiers {
        let hits: Vec<&Runtime> = all.iter().copied().filter(|r| tier(r)).collect();
        match hits.len() {
            0 => continue,
            1 => return Ok(hits[0].clone()),
            _ => {
                return Err(format!(
                    "runtime {spec:?} is ambiguous: {}; give <backend>/<session> or the id",
                    list(&hits)
                ))
            }
        }
    }
    Err(format!("no runtime {spec:?}; runtimes: {}", list(&all)))
}

/// Ids of existing entities a command input names (any depth).
fn named_ids(v: &Value, out: &mut Vec<(String, String)>) {
    match v {
        Value::Object(m) => {
            for (k, x) in m {
                let kind = match k.as_str() {
                    "workspace_id" | "before_workspace_id" | "new_tab_in" => Some("workspace"),
                    "tab_id" | "before_tab_id" => Some("tab"),
                    "pane_id" | "with_pane_id" | "beside_pane_id" => Some("pane"),
                    "terminal_id" => Some("terminal"),
                    _ => None,
                };
                match (kind, x.as_str()) {
                    (Some(kind), Some(id)) => out.push((kind.to_owned(), id.to_owned())),
                    _ => named_ids(x, out),
                }
            }
        }
        Value::Array(a) => a.iter().for_each(|x| named_ids(x, out)),
        _ => {}
    }
}

/// The runtime owning an entity of the catalog.
fn owner(state: &CatalogState, kind: &str, id: &str) -> Option<RuntimeId> {
    match kind {
        "workspace" => state.workspace(id).map(|w| w.runtime_id.clone()),
        "tab" => state
            .tab(id)
            .and_then(|t| state.workspace(t.workspace_id.as_str()))
            .map(|w| w.runtime_id.clone()),
        "pane" => state
            .pane(id)
            .and_then(|p| state.workspace(p.workspace_id.as_str()))
            .map(|w| w.runtime_id.clone()),
        "terminal" => state.terminal(id).map(|t| t.runtime_id.clone()),
        _ => None,
    }
}

/// The runtime a management command goes to: `spec` if given, else the
/// owner of the entities its input names, else the only runtime that
/// supports it.
pub fn for_command(
    state: &CatalogState,
    spec: Option<&str>,
    command: &ManagementCommand,
) -> Result<Runtime, String> {
    select(state, spec, &command.input(), |r| {
        command.supported_by(&r.capabilities)
    })
}

/// [`for_command`] for a command given as `kind` and JSON `input` (any
/// kind: a management kind is checked with its typed capability rule,
/// another kind by its name in the runtime's capabilities).
pub fn for_input(
    state: &CatalogState,
    spec: Option<&str>,
    kind: &str,
    input: &Value,
) -> Result<Runtime, String> {
    match ManagementCommand::parse(kind, input) {
        Ok(Some(c)) => for_command(state, spec, &c),
        Ok(None) => select(state, spec, input, |r| {
            r.capabilities.iter().any(|c| split_capability(c).0 == kind)
        }),
        Err(e) => Err(format!("invalid input for {kind}: {e}")),
    }
}

fn select(
    state: &CatalogState,
    spec: Option<&str>,
    input: &Value,
    supports: impl Fn(&Runtime) -> bool,
) -> Result<Runtime, String> {
    if let Some(s) = spec {
        return find(state, s);
    }
    let mut ids = Vec::new();
    named_ids(input, &mut ids);
    let mut owners: Vec<RuntimeId> = ids
        .iter()
        .filter_map(|(k, id)| owner(state, k, id))
        .collect();
    owners.dedup();
    owners.sort();
    owners.dedup();
    match owners.as_slice() {
        [one] => {
            return state
                .runtimes()
                .find(|r| &r.id == one)
                .cloned()
                .ok_or_else(|| format!("no runtime {one}"))
        }
        [] => {}
        many => {
            return Err(format!(
                "the input names entities of several runtimes ({}); name the runtime",
                many.iter()
                    .map(|r| r.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ))
        }
    }
    let able: Vec<&Runtime> = state.runtimes().filter(|r| supports(r)).collect();
    match able.as_slice() {
        [one] => Ok((*one).clone()),
        [] => Err("no runtime that supports this command".into()),
        many => Err(format!(
            "several runtimes support this command ({}); name the runtime",
            list(many)
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use yahui_protocol::catalog::CatalogSnapshot;

    fn state() -> CatalogState {
        let rt = |id: &str, backend: &str, session: &str, caps: &[&str]| {
            json!({"id": id, "machine_id": "m", "backend": backend, "session_name": session,
                   "epoch": "e", "revision": "1", "freshness": "live", "observed_at": "x",
                   "capabilities": caps})
        };
        let snap: CatalogSnapshot = serde_json::from_value(json!({
            "machine_id": "m", "revision": "1",
            "runtimes": [
                rt("rt_h", "herdr", "default", &["workspace.create", "workspace.rename"]),
                rt("rt_c", "herdr-core", "default", &["workspace.create", "workspace.rename", "terminal.remove"]),
                rt("rt_w", "herdr-core", "work", &["workspace.rename"]),
            ],
            "workspaces": [
                {"id": "ws_h", "runtime_id": "rt_h", "label": "a", "order": 0, "revision": "1"},
                {"id": "ws_c", "runtime_id": "rt_c", "label": "b", "order": 0, "revision": "1"},
            ],
            "tabs": [], "panes": [], "terminals": []
        }))
        .unwrap();
        CatalogState::from_snapshot(snap).unwrap()
    }

    fn cmd(k: &str, v: Value) -> ManagementCommand {
        ManagementCommand::parse(k, &v).unwrap().unwrap()
    }

    #[test]
    fn specs() {
        let s = state();
        assert_eq!(find(&s, "rt_c").unwrap().id.as_str(), "rt_c");
        assert_eq!(find(&s, "herdr-core/default").unwrap().id.as_str(), "rt_c");
        assert_eq!(find(&s, "herdr").unwrap().id.as_str(), "rt_h");
        assert_eq!(find(&s, "work").unwrap().id.as_str(), "rt_w");
        let e = find(&s, "default").unwrap_err();
        assert!(
            e.contains("ambiguous") && e.contains("herdr/default"),
            "{e}"
        );
        assert!(find(&s, "herdr-core").unwrap_err().contains("ambiguous"));
        assert!(find(&s, "nope").unwrap_err().contains("no runtime"));
    }

    #[test]
    fn commands_go_to_the_owner_of_what_they_name() {
        let s = state();
        let r = |c: &ManagementCommand| for_command(&s, None, c).map(|r| r.id.0);
        assert_eq!(
            r(&cmd(
                "workspace.rename",
                json!({"workspace_id": "ws_c", "label": "x"})
            ))
            .unwrap(),
            "rt_c"
        );
        assert_eq!(
            r(&cmd(
                "workspace.rename",
                json!({"workspace_id": "ws_h", "label": "x"})
            ))
            .unwrap(),
            "rt_h"
        );
        // Names nothing: only one runtime supports terminal.remove... by kind.
        let e = r(&cmd("workspace.create", json!({"folder": "/"}))).unwrap_err();
        assert!(e.contains("name the runtime"), "{e}");
        // Several owners.
        let e = r(&cmd(
            "workspace.move",
            json!({"workspace_id": "ws_h", "before_workspace_id": "ws_c"}),
        ))
        .unwrap_err();
        assert!(e.contains("several runtimes"), "{e}");
        // An explicit spec wins.
        assert_eq!(
            for_command(
                &s,
                Some("herdr"),
                &cmd("workspace.create", json!({"folder": "/"}))
            )
            .unwrap()
            .id
            .as_str(),
            "rt_h"
        );
    }
}
