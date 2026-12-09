//! Worktree flows against a real Herdr v0.9.5: worktree groups (close and
//! move), the flagged and enriched `worktree.list`, `name_taken` details,
//! rename scope, group-close refusals, and what Herdr does not support. Run
//! with `HERDR_BIN=/path/to/herdr cargo test -p yahui-backend-herdr --test
//! live_ux -- --include-ignored`.

mod common;

use common::*;
use serde_json::{json, Value};
use std::time::Duration;
use yahui_protocol::catalog::CatalogState;

fn live(st: &CatalogState) -> bool {
    st.runtimes().next().is_some_and(|r| r.freshness.as_str() == "live")
}

fn order(st: &CatalogState) -> Vec<String> {
    let mut v: Vec<_> = st.workspaces().map(|w| (w.order, w.id.to_string())).collect();
    v.sort();
    v.into_iter().map(|(_, id)| id).collect()
}

#[test]
#[ignore = "set HERDR_BIN to a herdr v0.9.5 binary to run"]
fn worktree_groups_list_facts_and_contract_details() {
    let h = Herdr::started();
    let repo = h.work().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q"]);
    std::fs::write(repo.join("README"), "x\n").unwrap();
    git(&repo, &["add", "README"]);
    git(&repo, &["commit", "-q", "-m", "init"]);

    let gw = Gateway::new(&h);
    let (mut c, mut m) = connect(&gw);
    m.until(&mut c, "live runtime", live);
    let rt = m.runtime().id.to_string();
    let caps = m.runtime().capabilities.clone();
    for cap in ["workspace.close:group", "workspace.move:group"] {
        assert!(caps.iter().any(|c| c == cap), "{cap}: {caps:?}");
    }
    for cap in ["worktree.remove:path", "workspace.rename:auto", "tab.rename:auto"] {
        assert!(!caps.iter().any(|c| c == cap), "{cap}: {caps:?}");
    }
    let src = s(&run(&mut c, &m, "workspace.create", json!({"folder": repo, "label": "repo"}))["workspace_id"]);
    m.converge(&mut c, &h, &rt);
    let feat_path = h.home().join("wt-feat");
    let r = run(
        &mut c,
        &m,
        "worktree.create",
        json!({"workspace_id": src, "branch": "feat", "path": feat_path}),
    );
    let feat = s(&r["workspace_id"]);
    // Herdr records the membership of both: a group, closed with its parent.
    m.until(&mut c, "the worktree group", |st| {
        st.workspace(&src)
            .and_then(|w| w.worktree_group.as_ref())
            .is_some_and(|g| g.member_workspace_ids.iter().any(|x| x.as_str() == feat))
    });
    let g = m.state.workspace(&src).unwrap().worktree_group.clone().unwrap();
    assert_eq!(g.parent_workspace_id.as_str(), src);
    assert!(g.close_closes_group);
    assert_eq!(m.state.workspace(&feat).unwrap().worktree_group.as_ref(), Some(&g));
    // Herdr cannot tell whether a shell is busy.
    assert!(m.state.terminals().all(|t| t.busy.is_none()));

    // worktree.list: flags and facts read with git by the source.
    let list = |c: &mut Client, m: &Mirror| -> Vec<Value> {
        c.ok(
            "worktree.list",
            json!({"machine_id": m.machine, "runtime_id": rt, "workspace_id": src}),
        )["worktrees"]
            .as_array()
            .unwrap()
            .clone()
    };
    let gone = h.home().join("wt-gone");
    git(&repo, &["worktree", "add", "-q", "-b", "gone", gone.to_str().unwrap()]);
    std::fs::remove_dir_all(&gone).unwrap();
    std::fs::write(feat_path.join("new.txt"), "x").unwrap();
    let l = list(&mut c, &m);
    let by = |b: &str| l.iter().find(|e| e["branch"] == b).unwrap_or_else(|| panic!("{b}: {l:?}")).clone();
    let (main_e, feat_e, gone_e) = (by("main"), by("feat"), by("gone"));
    assert_eq!(main_e["is_main"], true, "{main_e}");
    assert_eq!((main_e["dirty"].clone(), main_e["changes"].clone()), (json!(false), json!(0)));
    assert!(main_e["last_commit_at"].as_str().is_some_and(|t| t.ends_with('Z')), "{main_e}");
    assert_eq!(feat_e["is_linked"], true);
    assert_eq!(feat_e["workspace_id"], feat.as_str());
    assert_eq!((feat_e["dirty"].clone(), feat_e["changes"].clone()), (json!(true), json!(1)));
    // A prunable row is kept and flagged; its facts are unknown.
    assert_eq!(gone_e["prunable"], true, "{gone_e}");
    assert!(gone_e.get("dirty").is_none() && gone_e.get("last_commit_at").is_none(), "{gone_e}");
    std::fs::remove_file(feat_path.join("new.txt")).unwrap();

    // name_taken says which name.
    let rec = fails(
        &mut c,
        &m,
        "worktree.create",
        json!({"workspace_id": src, "branch": "feat", "path": h.home().join("wt-dup")}),
        "name_taken",
    );
    assert_eq!(rec["error"]["details"]["conflict"], "branch", "{rec}");
    assert_eq!(rec["error"]["details"]["herdr_code"], "worktree_create_failed", "{rec}");
    // Herdr's default path: still the branch.
    let rec = fails(
        &mut c,
        &m,
        "worktree.create",
        json!({"workspace_id": src, "branch": "feat"}),
        "name_taken",
    );
    assert_eq!(rec["error"]["details"]["conflict"], "branch", "{rec}");
    let rec = fails(
        &mut c,
        &m,
        "worktree.create",
        json!({"workspace_id": src, "branch": "fresh", "path": feat_path}),
        "name_taken",
    );
    assert_eq!(rec["error"]["details"]["conflict"], "path", "{rec}");
    // Renames never collide (Herdr keeps duplicate labels).
    run(&mut c, &m, "workspace.rename", json!({"workspace_id": feat, "label": "repo"}));
    // Herdr cannot remove a checkout that is not open.
    fails(
        &mut c,
        &m,
        "worktree.remove",
        json!({"workspace_id": src, "path": gone, "force": false}),
        "command_not_supported",
    );

    // Group moves: workspace.move_block.
    let other = s(&run(&mut c, &m, "workspace.create", json!({"folder": h.home(), "label": "other"}))["workspace_id"]);
    m.converge(&mut c, &h, &rt);
    assert_eq!(order(&m.state), vec![src.clone(), feat.clone(), other.clone()]);
    run(&mut c, &m, "workspace.move", json!({"workspace_id": src, "group": true}));
    let want = vec![other.clone(), src.clone(), feat.clone()];
    m.until(&mut c, "group at the end", |st| order(st) == want);
    run(
        &mut c,
        &m,
        "workspace.move",
        json!({"workspace_id": src, "before_workspace_id": other, "group": true}),
    );
    let want = vec![src.clone(), feat.clone(), other.clone()];
    m.until(&mut c, "group first again", |st| order(st) == want);
    fails(
        &mut c,
        &m,
        "workspace.move",
        json!({"workspace_id": src, "before_workspace_id": feat, "group": true}),
        "invalid_input",
    );

    // Closing the parent alone is refused; closing its only tab is refused
    // by Herdr (confirm_close) as a group close.
    fails(
        &mut c,
        &m,
        "workspace.close",
        json!({"workspace_id": src, "terminals": "end", "group": false}),
        "group_close_required",
    );
    let tab = m
        .state
        .tabs()
        .find(|t| t.workspace_id.as_str() == src)
        .unwrap()
        .id
        .to_string();
    if m.state.tabs().filter(|t| t.workspace_id.as_str() == src).count() == 1 {
        let rec = fails(
            &mut c,
            &m,
            "tab.close",
            json!({"tab_id": tab, "terminals": "end"}),
            "group_close_required",
        );
        assert_eq!(rec["error"]["details"]["herdr_code"], "confirmation_required", "{rec}");
    }
    // Without `group`: Herdr closes the whole group.
    run(&mut c, &m, "workspace.close", json!({"workspace_id": src, "terminals": "end"}));
    m.until(&mut c, "the group closed", |st| {
        st.workspace(&src).is_none() && st.workspace(&feat).is_none()
    });
    assert!(m.state.workspace(&other).is_some());
    std::thread::sleep(Duration::from_millis(200));
    m.converge(&mut c, &h, &rt);
    m.assert_matches_get(&mut c);
}
