//! The source behaviour the redesigned management flows rely on, against
//! the fake backend: worktree groups in the catalog and the
//! `group` options of `workspace.close`/`workspace.move`, `worktree.remove
//! {path}`, the richer `worktree.list`, command records that name their
//! target objects, and the scope of `name_taken`.

mod common;

use common::*;
use serde_json::{json, Value};
use yahui_protocol::catalog::{CatalogState, Runtime};

struct T {
    c: Client,
    m: Mirror,
    machine: String,
}

impl T {
    fn new(env: &Env) -> T {
        let mut c = env.connect();
        let machine = hello_machine(&mut c);
        let m = Mirror::watch(&mut c, &machine);
        T { c, m, machine }
    }

    fn rt(&self, session: &str) -> Runtime {
        self.m.runtime(session)
    }

    fn submit(&mut self, kind: &str, input: Value) -> Value {
        let rt = self.rt("main");
        submit(&mut self.c, &self.machine, &rt, kind, input)
    }

    fn run(&mut self, kind: &str, input: Value) -> Value {
        let rec = self.submit(kind, input);
        assert_eq!(rec["state"], "submitted", "{kind}: {rec}");
        rec
    }

    fn fails(&mut self, kind: &str, input: Value, code: &str) -> Value {
        let rec = self.submit(kind, input);
        assert_eq!(rec["state"], "failed", "{kind}: {rec}");
        assert_eq!(rec["error"]["code"], code, "{kind}: {rec}");
        rec
    }

    fn until(&mut self, pred: impl Fn(&CatalogState) -> bool) {
        self.m.until(&mut self.c, pred);
    }

    fn order(&self) -> Vec<String> {
        let rt = self.rt("main").id;
        let mut v: Vec<_> = self
            .m
            .state
            .workspaces()
            .filter(|w| w.runtime_id == rt)
            .map(|w| (w.order, w.id.to_string()))
            .collect();
        v.sort();
        v.into_iter().map(|(_, id)| id).collect()
    }

    fn capability(&mut self, name: &str, on: bool) {
        self.c.ok(
            "fake.capability",
            json!({"session": "main", "name": name, "on": on}),
        );
        let rt = self.rt("main").id;
        let name = name.to_owned();
        self.until(move |s| {
            s.runtime(rt.as_str())
                .unwrap()
                .capabilities
                .iter()
                .any(|c| *c == name)
                == on
        });
    }
}

fn s(v: &Value) -> String {
    v.as_str().unwrap().to_owned()
}

/// Opens two linked worktrees of `alpha`: (alpha, [b1, b2]).
fn make_group(t: &mut T) -> (String, Vec<String>) {
    let main = t.rt("main").id;
    let alpha = ws_by_label(&t.m, main.as_str(), "alpha").id.to_string();
    let mut members = Vec::new();
    for b in ["g1", "g2"] {
        let r = t.run(
            "worktree.create",
            json!({"workspace_id": alpha, "branch": b}),
        );
        members.push(s(&r["result"]["workspace_id"]));
    }
    let ms = members.clone();
    t.until(|st| ms.iter().all(|m| st.workspace(m).is_some()));
    (alpha, members)
}

#[test]
fn worktree_groups_in_the_catalog_and_group_moves() {
    let env = Env::new();
    let _d = env.spawn_daemon();
    let mut t = T::new(&env);
    let main = t.rt("main").id;
    let beta = ws_by_label(&t.m, main.as_str(), "Beta").id.to_string();
    // No group before a linked worktree is open.
    assert!(t.m.state.workspaces().all(|w| w.worktree_group.is_none()));
    let (alpha, members) = make_group(&mut t);
    let m2 = members.clone();
    t.until(|st| {
        st.workspace(&m2[1])
            .and_then(|w| w.worktree_group.as_ref())
            .is_some_and(|g| g.member_workspace_ids.len() == 2)
    });
    // The same group object on the parent and every member, public IDs.
    let g = t.m.state.workspace(&alpha).unwrap().worktree_group.clone().unwrap();
    assert_eq!(g.parent_workspace_id.as_str(), alpha);
    assert_eq!(
        g.member_workspace_ids.iter().map(|m| m.to_string()).collect::<Vec<_>>(),
        members
    );
    // herdr-core-like: closing the parent closes only the parent.
    assert!(!g.close_closes_group);
    for m in &members {
        assert_eq!(t.m.state.workspace(m).unwrap().worktree_group.as_ref(), Some(&g));
    }
    assert!(t.m.state.workspace(&beta).unwrap().worktree_group.is_none());

    // Seed order: alpha, Beta, g1, g2. A group move puts the block before Beta.
    assert_eq!(t.order(), vec![alpha.clone(), beta.clone(), members[0].clone(), members[1].clone()]);
    t.run(
        "workspace.move",
        json!({"workspace_id": alpha, "before_workspace_id": beta, "group": true}),
    );
    let want = vec![alpha.clone(), members[0].clone(), members[1].clone(), beta.clone()];
    let w2 = want.clone();
    let rt = main.clone();
    t.until(move |st| {
        let mut v: Vec<_> = st
            .workspaces()
            .filter(|w| w.runtime_id == rt)
            .map(|w| (w.order, w.id.to_string()))
            .collect();
        v.sort();
        v.into_iter().map(|(_, id)| id).collect::<Vec<_>>() == w2
    });
    // To the end, as a block.
    t.run("workspace.move", json!({"workspace_id": alpha, "group": true}));
    let want = vec![beta.clone(), alpha.clone(), members[0].clone(), members[1].clone()];
    let rt = main.clone();
    let w2 = want.clone();
    t.until(move |st| {
        let mut v: Vec<_> = st
            .workspaces()
            .filter(|w| w.runtime_id == rt)
            .map(|w| (w.order, w.id.to_string()))
            .collect();
        v.sort();
        v.into_iter().map(|(_, id)| id).collect::<Vec<_>>() == w2
    });
    // Before one of its own members: refused.
    t.fails(
        "workspace.move",
        json!({"workspace_id": alpha, "before_workspace_id": members[1], "group": true}),
        "invalid_input",
    );
    // Without `group`: the parent alone.
    t.run("workspace.move", json!({"workspace_id": alpha, "before_workspace_id": beta}));
    let rt = main.clone();
    let (a2, b2) = (alpha.clone(), beta.clone());
    t.until(move |st| {
        let mut v: Vec<_> = st
            .workspaces()
            .filter(|w| w.runtime_id == rt)
            .map(|w| (w.order, w.id.to_string()))
            .collect();
        v.sort();
        v.first().map(|x| x.1.clone()) == Some(a2.clone()) && v.get(1).map(|x| x.1.clone()) == Some(b2.clone())
    });

    // The option needs its capability.
    t.capability("workspace.move:group", false);
    t.fails(
        "workspace.move",
        json!({"workspace_id": alpha, "group": true}),
        "command_not_supported",
    );
}

#[test]
fn group_close_rules() {
    let env = Env::new();
    let _d = env.spawn_daemon();
    let mut t = T::new(&env);
    let (alpha, members) = make_group(&mut t);
    // herdr-core-like: `group: true` closes the parent and its members.
    t.run(
        "workspace.close",
        json!({"workspace_id": members[0], "terminals": "end", "group": true}),
    );
    // A member is not a parent: only itself closes.
    let m0 = members[0].clone();
    t.until(|st| st.workspace(&m0).is_none());
    assert!(t.m.state.workspace(&alpha).is_some());
    assert!(t.m.state.workspace(&members[1]).is_some());
    t.run(
        "workspace.close",
        json!({"workspace_id": alpha, "terminals": "end", "group": true}),
    );
    let (a, m1) = (alpha.clone(), members[1].clone());
    t.until(|st| st.workspace(&a).is_none() && st.workspace(&m1).is_none());

    // Herdr-like (a session without `terminal.unplace` behaves as Herdr):
    // closing a group parent closes the group; refusing that is an error.
    let env = Env::new();
    let _d = env.spawn_daemon();
    let mut t = T::new(&env);
    t.capability("terminal.unplace", false);
    let (alpha, members) = make_group(&mut t);
    let a = alpha.clone();
    t.until(|st| {
        st.workspace(&a)
            .and_then(|w| w.worktree_group.as_ref())
            .is_some_and(|g| g.close_closes_group && g.member_workspace_ids.len() == 2)
    });
    t.fails(
        "workspace.close",
        json!({"workspace_id": alpha, "terminals": "end", "group": false}),
        "group_close_required",
    );
    t.run(
        "workspace.close",
        json!({"workspace_id": alpha, "terminals": "end"}),
    );
    let (a, m) = (alpha.clone(), members.clone());
    t.until(|st| st.workspace(&a).is_none() && m.iter().all(|x| st.workspace(x).is_none()));
}

#[test]
fn worktree_list_flags_and_remove_by_path() {
    let env = Env::new();
    let _d = env.spawn_daemon();
    let mut t = T::new(&env);
    let main = t.rt("main");
    let alpha = ws_by_label(&t.m, main.id.as_str(), "alpha").id.to_string();
    let list = |t: &mut T| -> Vec<Value> {
        let rt = t.rt("main");
        t.c.ok(
            "worktree.list",
            json!({"machine_id": t.machine, "runtime_id": rt.id, "workspace_id": alpha}),
        )["worktrees"]
            .as_array()
            .unwrap()
            .clone()
    };
    let wts = list(&mut t);
    assert_eq!(wts.len(), 3);
    assert_eq!(wts[0]["is_main"], true);
    assert!(wts[0].get("is_linked").is_none(), "false flags are omitted: {}", wts[0]);
    assert_eq!(wts[1]["is_linked"], true);
    // The backend's own dirtiness is kept; the commit time of a path that
    // is not on disk is unknown (absent), never guessed.
    assert_eq!((wts[1]["dirty"].clone(), wts[1]["changes"].clone()), (json!(false), json!(0)));
    assert_eq!((wts[2]["dirty"].clone(), wts[2]["changes"].clone()), (json!(true), json!(1)));
    assert!(wts.iter().all(|w| w.get("last_commit_at").is_none()));

    // Remove an unopened checkout by path.
    let feature = s(&wts[1]["path"]);
    let dirty = s(&wts[2]["path"]);
    let rec = t.run(
        "worktree.remove",
        json!({"workspace_id": alpha, "path": feature, "force": false}),
    );
    // The record names the source workspace as its target.
    assert_eq!(rec["target"]["workspace_id"], alpha.as_str());
    assert_eq!(list(&mut t).len(), 2);
    // Dirty: refused without force, removed with it.
    t.fails(
        "worktree.remove",
        json!({"workspace_id": alpha, "path": dirty, "force": false}),
        "worktree_dirty",
    );
    t.run(
        "worktree.remove",
        json!({"workspace_id": alpha, "path": dirty, "force": true}),
    );
    assert_eq!(list(&mut t).len(), 1);
    // The main checkout is refused.
    t.fails(
        "worktree.remove",
        json!({"workspace_id": alpha, "path": "/home/u/alpha", "force": true}),
        "invalid_input",
    );
    // An open checkout by path: its workspace closes too.
    let r = t.run(
        "worktree.create",
        json!({"workspace_id": alpha, "branch": "open-one"}),
    );
    let ws = s(&r["result"]["workspace_id"]);
    let w2 = ws.clone();
    t.until(|st| st.workspace(&w2).is_some());
    let path = list(&mut t)
        .iter()
        .find(|w| w["workspace_id"] == ws.as_str())
        .map(|w| s(&w["path"]))
        .unwrap();
    t.run(
        "worktree.remove",
        json!({"workspace_id": alpha, "path": path, "force": false}),
    );
    t.until(|st| st.workspace(&ws).is_none());

    // Herdr-like sessions do not list the option: refused before dispatch.
    let lite = t.rt("lite");
    let lws = t
        .m
        .state
        .workspaces()
        .find(|w| w.runtime_id == lite.id)
        .unwrap()
        .id
        .to_string();
    let rec = submit(
        &mut t.c,
        &t.machine,
        &lite,
        "worktree.remove",
        json!({"workspace_id": lws, "path": "/x", "force": false}),
    );
    assert_eq!(rec["error"]["code"], "command_not_supported", "{rec}");
}

#[test]
fn command_records_name_their_targets() {
    let env = Env::new();
    let _d = env.spawn_daemon();
    let mut t = T::new(&env);
    let main = t.rt("main").id;
    let alpha = ws_by_label(&t.m, main.as_str(), "alpha").id.to_string();
    let tab = t
        .m
        .state
        .tabs()
        .find(|x| x.workspace_id.as_str() == alpha && x.pane_ids.len() == 2)
        .unwrap()
        .clone();
    let pane = tab.pane_ids[0].to_string();
    let other = tab.pane_ids[1].to_string();
    let term = t
        .m
        .state
        .pane(&pane)
        .unwrap()
        .content
        .terminal_id()
        .unwrap()
        .to_string();

    let rec = t.run("workspace.rename", json!({"workspace_id": alpha, "label": "A"}));
    assert_eq!(rec["target"]["workspace_id"], alpha.as_str());
    assert_eq!(rec["target"]["runtime_id"], main.as_str());
    assert!(rec["target"].get("tab_id").is_none(), "{rec}");
    // command.get carries the same target.
    let got = t.c.ok(
        "command.get",
        json!({"machine_id": t.machine, "command_id": rec["id"]}),
    );
    assert_eq!(got["target"], rec["target"]);
    assert_eq!(got["kind"], "workspace.rename");

    let rec = t.run("tab.rename", json!({"tab_id": tab.id, "label": "T"}));
    assert_eq!(rec["target"]["tab_id"], tab.id.as_str());
    let rec = t.run("pane.swap", json!({"pane_id": pane, "with_pane_id": other}));
    assert_eq!(rec["target"]["pane_id"], pane.as_str());
    let rec = t.run("tab.create", json!({"workspace_id": alpha}));
    assert_eq!(rec["target"]["workspace_id"], alpha.as_str());
    let rec = t.run("workspace.create", json!({"folder": "/w/x"}));
    assert_eq!(rec["target"], json!({"runtime_id": main.as_str()}));
    let rec = t.run("terminal.end", json!({"terminal_id": term}));
    assert_eq!(rec["target"]["terminal_id"], term.as_str());
    // A refused command names its target too.
    let rec = t.fails(
        "workspace.close",
        json!({"workspace_id": "w-gone", "terminals": "end"}),
        "target_stale",
    );
    assert_eq!(rec["target"]["workspace_id"], "w-gone");
}

#[test]
fn name_taken_scope() {
    let env = Env::new();
    let _d = env.spawn_daemon();
    let mut t = T::new(&env);
    let main = t.rt("main").id;
    let alpha = ws_by_label(&t.m, main.as_str(), "alpha").id.to_string();
    let beta = ws_by_label(&t.m, main.as_str(), "Beta").id.to_string();
    // Labels need not be unique: renaming to an existing label succeeds.
    t.run("workspace.rename", json!({"workspace_id": alpha, "label": "Beta"}));
    let tabs: Vec<String> = t
        .m
        .state
        .tabs()
        .filter(|x| x.workspace_id.as_str() == alpha)
        .map(|x| x.id.to_string())
        .collect();
    t.run("tab.rename", json!({"tab_id": tabs[0], "label": "same"}));
    t.run("tab.rename", json!({"tab_id": tabs[1], "label": "same"}));
    let _ = beta;
    // worktree.create: a branch that already has a checkout.
    t.fails(
        "worktree.create",
        json!({"workspace_id": alpha, "branch": "feature"}),
        "name_taken",
    );
}
