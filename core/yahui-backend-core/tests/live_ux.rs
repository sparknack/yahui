//! Worktree flows against a real herdr-core: worktree groups (close and
//! move on request only), `worktree.remove {path}`, the flagged and enriched
//! `worktree.list`, `name_taken` details, automatic names, and `busy`. Run
//! with `HC_BIN=/path/to/hc cargo test -p yahui-backend-core --test live_ux
//! -- --include-ignored`.

mod common;

use common::*;
use serde_json::{json, Value};
use std::time::Duration;
use yahui_protocol::catalog::{CatalogState, Freshness};

fn live(st: &CatalogState) -> bool {
    st.runtimes().any(|r| r.freshness == Freshness::Live)
}

fn order(st: &CatalogState) -> Vec<String> {
    let mut v: Vec<_> = st.workspaces().map(|w| (w.order, w.id.to_string())).collect();
    v.sort();
    v.into_iter().map(|(_, id)| id).collect()
}

fn linked(m: &mut Mirror, c: &mut Client, ws: &str) {
    m.until(c, "linked worktree facts", |st| {
        st.workspace(ws)
            .is_some_and(|w| w.worktree.as_ref().is_some_and(|x| x.is_linked_worktree))
    });
}

#[test]
#[ignore = "set HC_BIN to a herdr-core (hc) 0.1.21 binary to run"]
fn worktree_groups_remove_by_path_and_list_facts() {
    let core = Core::started();
    let gw = Gateway::new(&core);
    let (mut c, mut m) = connect(&gw);
    m.until(&mut c, "live runtime", live);
    let caps = m.runtime().capabilities.clone();
    for cap in [
        "workspace.close:group",
        "workspace.move:group",
        "worktree.remove:path",
        "workspace.rename:auto",
        "tab.rename:auto",
    ] {
        assert!(caps.iter().any(|c| c == cap), "{cap}: {caps:?}");
    }
    let repo = core.work().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q"]);
    std::fs::write(repo.join("a.txt"), "a\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-qm", "init"]);
    let rt = m.runtime().id.to_string();

    let r = run(&mut c, &m, "workspace.create", json!({"folder": repo}));
    let src = s(&r["workspace_id"]);
    ids_resolve(&mut m, &mut c, &r);
    m.until(&mut c, "repository facts", |st| {
        st.workspace(&src).is_some_and(|w| w.worktree.is_some())
    });
    let mut members = Vec::new();
    for b in ["feat", "feat2"] {
        let r = run(&mut c, &m, "worktree.create", json!({"workspace_id": src, "branch": b}));
        let w = s(&r["workspace_id"]);
        ids_resolve(&mut m, &mut c, &r);
        linked(&mut m, &mut c, &w);
        members.push(w);
    }
    // A group, closed whole only on request.
    let ms = members.clone();
    m.until(&mut c, "the group", |st| {
        st.workspace(&src)
            .and_then(|w| w.worktree_group.as_ref())
            .is_some_and(|g| g.member_workspace_ids.iter().map(|x| x.to_string()).collect::<Vec<_>>() == ms)
    });
    let g = m.state.workspace(&src).unwrap().worktree_group.clone().unwrap();
    assert!(!g.close_closes_group);
    assert_eq!(m.state.workspace(&members[0]).unwrap().worktree_group.as_ref(), Some(&g));

    // worktree.list: flags and git facts; a prunable row is kept.
    let list = |c: &mut Client, m: &Mirror| -> Vec<Value> {
        c.ok(
            "worktree.list",
            json!({"machine_id": m.machine, "runtime_id": rt, "workspace_id": src}),
        )["worktrees"]
            .as_array()
            .unwrap()
            .clone()
    };
    let gone = core.work().join("gone");
    git(&repo, &["worktree", "add", "-q", "-b", "gone", gone.to_str().unwrap()]);
    std::fs::remove_dir_all(&gone).unwrap();
    let loose = core.work().join("loose");
    git(&repo, &["worktree", "add", "-q", "--detach", loose.to_str().unwrap()]);
    let feat_path = m.state.workspace(&members[0]).unwrap().worktree.as_ref().unwrap().checkout_path.clone();
    std::fs::write(std::path::Path::new(&feat_path).join("n1"), "x").unwrap();
    std::fs::write(std::path::Path::new(&feat_path).join("a.txt"), "changed\n").unwrap();
    let l = list(&mut c, &m);
    let at = |p: &str| l.iter().find(|e| e["path"] == p).unwrap_or_else(|| panic!("{p}: {l:?}")).clone();
    let main_e = at(repo.to_str().unwrap());
    assert_eq!((main_e["is_main"].clone(), main_e["dirty"].clone()), (json!(true), json!(false)));
    assert!(main_e["last_commit_at"].as_str().is_some_and(|t| t.ends_with('Z')));
    let feat_e = at(&feat_path);
    assert_eq!(feat_e["is_linked"], true);
    assert_eq!((feat_e["dirty"].clone(), feat_e["changes"].clone()), (json!(true), json!(2)), "{feat_e}");
    let gone_e = at(gone.to_str().unwrap());
    assert_eq!(gone_e["prunable"], true);
    assert!(gone_e.get("workspace_id").is_none_or(Value::is_null) && gone_e.get("dirty").is_none());
    let loose_e = at(loose.to_str().unwrap());
    assert_eq!(loose_e["detached"], true, "{loose_e}");
    assert!(loose_e["branch"].is_null());
    git(std::path::Path::new(&feat_path), &["checkout", "-q", "--", "a.txt"]);
    std::fs::remove_file(std::path::Path::new(&feat_path).join("n1")).unwrap();

    // name_taken says which name.
    let rec = fails(&mut c, &m, "worktree.create", json!({"workspace_id": src, "branch": "feat"}), "name_taken");
    assert_eq!(rec["error"]["details"]["conflict"], "branch", "{rec}");
    let rec = fails(
        &mut c,
        &m,
        "worktree.create",
        json!({"workspace_id": src, "branch": "fresh", "path": feat_path}),
        "name_taken",
    );
    assert_eq!(rec["error"]["details"]["conflict"], "path", "{rec}");

    // Remove by path: an unopened checkout, a prunable record, the main
    // checkout refused.
    run(&mut c, &m, "worktree.remove", json!({"workspace_id": src, "path": loose, "force": false}));
    assert!(!loose.exists());
    run(&mut c, &m, "worktree.remove", json!({"workspace_id": src, "path": gone, "force": false}));
    let l = list(&mut c, &m);
    assert!(!l.iter().any(|e| e["path"] == gone.to_str().unwrap() || e["path"] == loose.to_str().unwrap()), "{l:?}");
    fails(
        &mut c,
        &m,
        "worktree.remove",
        json!({"workspace_id": src, "path": repo, "force": true}),
        "command_not_supported",
    );

    // Group move (a block, parent first), then the parent alone.
    let r = run(&mut c, &m, "workspace.create", json!({"folder": core.work()}));
    let other = s(&r["workspace_id"]);
    ids_resolve(&mut m, &mut c, &r);
    let start = order(&m.state);
    assert_eq!(start, vec![src.clone(), members[0].clone(), members[1].clone(), other.clone()]);
    run(&mut c, &m, "workspace.move", json!({"workspace_id": src, "group": true}));
    let want = vec![other.clone(), src.clone(), members[0].clone(), members[1].clone()];
    m.until(&mut c, "the group at the end", |st| order(st) == want);
    run(
        &mut c,
        &m,
        "workspace.move",
        json!({"workspace_id": src, "before_workspace_id": other, "group": true}),
    );
    let want = vec![src.clone(), members[0].clone(), members[1].clone(), other.clone()];
    m.until(&mut c, "the group first", |st| order(st) == want);

    // Automatic names: an empty label.
    run(&mut c, &m, "workspace.rename", json!({"workspace_id": other, "label": "x"}));
    m.until(&mut c, "named", |st| st.workspace(&other).is_some_and(|w| w.label == "x"));
    run(&mut c, &m, "workspace.rename", json!({"workspace_id": other, "label": ""}));
    m.until(&mut c, "named after its folder", |st| st.workspace(&other).is_some_and(|w| w.label == "work"));
    // Duplicate labels are fine.
    run(&mut c, &m, "workspace.rename", json!({"workspace_id": other, "label": "repo"}));

    // busy: a foreground program other than the shell.
    let tab = m.tabs_of(&other)[0].clone();
    let pane = m.panes_of_tab(&tab)[0].clone();
    let term = m.state.pane(&pane).unwrap().content.terminal_id().unwrap().to_string();
    m.until(&mut c, "an idle shell", |st| st.terminal(&term).is_some_and(|t| t.busy == Some(false)));
    let address = core
        .terminals()
        .into_keys()
        .find(|a| m.term_id(&gw, a) == term)
        .unwrap();
    core.ok("terminal.send", json!({"terminal": address, "text": "sleep 30", "force": true}));
    m.until(&mut c, "a busy shell", |st| st.terminal(&term).is_some_and(|t| t.busy == Some(true)));

    // Close the parent alone: the members stay, the group is gone.
    run(&mut c, &m, "workspace.close", json!({"workspace_id": src, "terminals": "end"}));
    let ms = members.clone();
    m.until(&mut c, "parent closed", |st| {
        st.workspace(&src).is_none() && ms.iter().all(|x| st.workspace(x).is_some_and(|w| w.worktree_group.is_none()))
    });
    // Reopen the main checkout from a member: a group again; close it whole.
    let r = run(&mut c, &m, "worktree.open", json!({"workspace_id": members[0], "path": repo}));
    let parent = s(&r["workspace_id"]);
    ids_resolve(&mut m, &mut c, &r);
    m.until(&mut c, "the group again", |st| {
        st.workspace(&parent).is_some_and(|w| w.worktree_group.is_some())
    });
    run(
        &mut c,
        &m,
        "workspace.close",
        json!({"workspace_id": parent, "terminals": "end", "group": true}),
    );
    let ms = members.clone();
    m.until(&mut c, "the group closed", |st| {
        st.workspace(&parent).is_none() && ms.iter().all(|x| st.workspace(x).is_none())
    });
    std::thread::sleep(Duration::from_millis(200));
    m.converge(&mut c, &core, &gw);
    m.assert_matches_get(&mut c);
}
