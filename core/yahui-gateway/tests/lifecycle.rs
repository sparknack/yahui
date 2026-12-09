//! Restarts, identity, single instance, signals, invalid snapshots, liveness.

mod common;

use common::*;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use yahui_protocol::catalog::{CatalogSnapshot, Freshness};

fn ids(s: &CatalogSnapshot) -> BTreeSet<String> {
    let mut v = BTreeSet::new();
    v.extend(s.runtimes.iter().map(|x| x.id.to_string()));
    v.extend(s.workspaces.iter().map(|x| x.id.to_string()));
    v.extend(s.tabs.iter().map(|x| x.id.to_string()));
    v.extend(s.panes.iter().map(|x| x.id.to_string()));
    v.extend(s.terminals.iter().map(|x| x.id.to_string()));
    v
}

fn snapshot(c: &mut Client, machine: &str) -> CatalogSnapshot {
    serde_json::from_value(c.ok("catalog.get", json!({"machine_id": machine}))["snapshot"].clone())
        .unwrap()
}

fn exec_count(c: &mut Client, label: &str) -> usize {
    c.ok("fake.exec_log", json!({}))
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["input"]["label"] == label)
        .count()
}

#[test]
fn dispatching_command_becomes_outcome_unknown_after_kill_9() {
    let env = Env::new();
    let mut d = env.spawn_daemon();
    let mut c = env.connect();
    let machine = hello_machine(&mut c);
    let m = Mirror::watch(&mut c, &machine);
    let rt = m.runtime("main");
    let ws = ws_by_label(&m, rt.id.as_str(), "Beta").id.clone();

    c.ok("fake.hold", json!({"kind": "workspace.rename"}));
    let id = unique("cmd");
    let params = submit_params(
        &machine,
        &rt,
        &id,
        "workspace.rename",
        json!({"workspace_id": ws, "label": "held"}),
    );
    let pending = c.send("command.submit", params.clone());

    // Another connection sees it durable in `dispatching`, and the fake has
    // (persistently) applied it but never acknowledges.
    let mut q = env.connect();
    hello_machine(&mut q);
    wait_for("dispatching", || {
        let r = q.call(
            "command.get",
            json!({"machine_id": machine, "command_id": id}),
        );
        (r["result"]["state"] == "dispatching").then_some(())
    });
    wait_for("fake applied the command", || {
        let w = env.fake_world();
        w["exec_log"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["input"]["label"] == "held")
            .then_some(())
    });
    // The submitter gets the non-final record once its wait expires.
    let r = c.response(&pending);
    assert_eq!(r["result"]["state"], "dispatching");

    d.kill9();
    drop(c);
    drop(q);
    assert!(env.socket.exists(), "kill -9 leaves the socket behind");

    let _d2 = env.spawn_daemon();
    let mut c = env.connect();
    assert_eq!(hello_machine(&mut c), machine);
    let rec = c.ok(
        "command.get",
        json!({"machine_id": machine, "command_id": id}),
    );
    assert_eq!(rec["state"], "outcome_unknown");
    assert_eq!(rec["error"]["code"], "outcome_unknown");
    assert_eq!(rec["error"]["retry"], "never");
    // Resubmitting the same ID returns the record; it is never re-dispatched.
    assert_eq!(c.ok("command.submit", params), rec);
    // Run something else to completion so that any re-dispatch would have happened.
    let rt = Mirror::watch(&mut c, &machine).runtime("main");
    let after = submit(
        &mut c,
        &machine,
        &rt,
        "workspace.rename",
        json!({"workspace_id": ws, "label": "after"}),
    );
    assert_eq!(after["state"], "submitted");
    assert_eq!(exec_count(&mut c, "held"), 1);
    assert_eq!(exec_count(&mut c, "after"), 1);
}

#[test]
fn identity_survives_restarts_and_cache_wipes_but_not_a_new_state_store() {
    let env = Env::new();
    let mut d = env.spawn_daemon();
    let mut c = env.connect();
    let machine = hello_machine(&mut c);
    let first = snapshot(&mut c, &machine);
    let first_ids = ids(&first);
    assert!(first_ids.len() > 20);
    drop(c);

    // Restart (clean) and wipe the cache: same machine, same IDs.
    assert!(d.terminate().success());
    std::fs::remove_dir_all(&env.cache).unwrap();
    let mut d = env.spawn_daemon();
    let mut c = env.connect();
    assert_eq!(hello_machine(&mut c), machine);
    let second = snapshot(&mut c, &machine);
    assert_eq!(ids(&second), first_ids);
    assert_eq!(second.workspaces, {
        // Same content apart from revisions, which belong to a cache epoch.
        let mut w = first.workspaces.clone();
        for (a, b) in w.iter_mut().zip(&second.workspaces) {
            a.revision = b.revision.clone();
        }
        w
    });

    // Restart after kill -9 too.
    drop(c);
    d.kill9();
    let mut d = env.spawn_daemon();
    let mut c = env.connect();
    assert_eq!(hello_machine(&mut c), machine);
    assert_eq!(ids(&snapshot(&mut c, &machine)), first_ids);

    // A backend restart (new epoch, same native IDs) keeps every ID.
    let mut m = Mirror::watch(&mut c, &machine);
    let old = m.runtime("main");
    c.ok("fake.restart", json!({"session": "main"}));
    m.until(&mut c, |s| {
        s.runtimes()
            .any(|r| r.session_name == "main" && r.epoch != old.epoch)
    });
    let new = m.runtime("main");
    assert_eq!(new.id, old.id);
    assert_eq!(new.freshness, Freshness::Live);
    assert_eq!(ids(&m.state.to_snapshot()), first_ids);
    // ... and commands for the previous epoch are refused.
    let ws = ws_by_label(&m, old.id.as_str(), "Beta").id.clone();
    let rec = submit(
        &mut c,
        &machine,
        &old,
        "workspace.rename",
        json!({"workspace_id": ws, "label": "x"}),
    );
    assert_eq!(rec["error"]["code"], "target_stale");
    assert_eq!(exec_count(&mut c, "x"), 0);
    drop(c);
    assert!(d.terminate().success());

    // A different state store (same backend world) is a different machine.
    let other_root = env.root.join("other");
    let mut env2 = Env::new().with_state(&other_root.join("state"), &other_root.join("cache"));
    env2.world = env.world.clone();
    let _d2 = env2.spawn_daemon();
    let mut c2 = env2.connect();
    let machine2 = hello_machine(&mut c2);
    assert_ne!(machine2, machine);
    let other_ids = ids(&snapshot(&mut c2, &machine2));
    assert_eq!(other_ids.len(), first_ids.len());
    assert!(other_ids.is_disjoint(&first_ids));
}

#[test]
fn single_instance_and_sigterm() {
    let env = Env::new();
    let mut d = env.spawn_daemon();
    let pid = d.pid();

    // Same state dir and socket.
    let out = env.command("source").output().unwrap();
    assert!(out.status.success(), "{out:?}");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("already running"), "{err}");
    // Same socket, different state dir: refused by the socket lock.
    let other = env.root.join("other");
    let mut env_b = Env::new().with_state(&other.join("state"), &other.join("cache"));
    env_b.socket = env.socket.clone();
    let out = env_b.command("source").output().unwrap();
    assert!(out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("already running"));

    // The first daemon is unaffected.
    let mut c = env.connect();
    hello_machine(&mut c);
    assert_eq!(env.daemon_pid(), Some(pid));
    // A client disconnecting abruptly does not hurt it either.
    drop(c);
    let mut c = env.connect();
    let machine = hello_machine(&mut c);
    c.ok("catalog.get", json!({"machine_id": machine}));
    drop(c);

    let st = d.terminate();
    assert!(st.success(), "{st}");
    assert!(!env.socket.exists(), "SIGTERM removes the socket");
    let log = env.read_log("daemon.log");
    assert!(log.contains("SIGTERM"), "{log}");
    assert!(log.contains("source stopped"), "{log}");
    // The locks were released: it starts again.
    let _d = env.spawn_daemon();
}

#[test]
fn invalid_backend_snapshot_is_not_published() {
    let env = Env::new();
    let _d = env.spawn_daemon();
    let mut c = env.connect();
    let machine = hello_machine(&mut c);
    let mut m = Mirror::watch(&mut c, &machine);
    let main = m.runtime("main");
    let edit = m.state.tabs().find(|t| t.label == "edit").unwrap().clone();

    c.ok("fake.corrupt", json!({"session": "main", "on": true}));
    let p = m.next_patch(&mut c);
    // Only the runtime changed: it is now stale; nothing dangling was published.
    assert_eq!(p.upserts.runtimes.len(), 1);
    assert_eq!(p.upserts.runtimes[0].id, main.id);
    assert_eq!(p.upserts.runtimes[0].freshness, Freshness::Stale);
    assert!(p.upserts.panes.is_empty() && p.upserts.tabs.is_empty() && p.deletes.is_empty());

    // Further changes are not published while snapshots stay invalid...
    let native_tab =
        c.ok("fake.world", json!({}))["sessions"]["main"]["workspaces"][0]["tabs"][0]["id"].clone();
    c.ok("fake.apply", json!({"session": "main", "kind": "tab.rename", "input": {"tab_id": native_tab, "label": "hidden"}}));
    // ...but the other runtime keeps working and its patch is the next event.
    let lite_ws = c.ok("fake.world", json!({}))["sessions"]["lite"]["workspaces"][0]["id"].clone();
    c.ok("fake.apply", json!({"session": "lite", "kind": "workspace.rename", "input": {"workspace_id": lite_ws, "label": "lite!"}}));
    let p = m.next_patch(&mut c);
    assert_eq!(p.upserts.workspaces.len(), 1);
    assert_eq!(p.upserts.workspaces[0].label, "lite!");
    assert!(
        p.upserts.tabs.is_empty(),
        "the corrupt runtime's change was not published"
    );
    assert_eq!(m.state.tab(edit.id.as_str()).unwrap().label, "edit");
    assert!(m.state.panes().all(|p| p.id.as_str() != "pane-dangling"));
    m.assert_matches_get(&mut c);
    // Commands to a stale runtime are refused before dispatch.
    let stale_rt = m.runtime("main");
    let rec = submit(
        &mut c,
        &machine,
        &stale_rt,
        "tab.rename",
        json!({"tab_id": edit.id, "label": "no"}),
    );
    assert_eq!(rec["error"]["code"], "runtime_offline");

    // Recovery publishes the current state.
    c.ok("fake.corrupt", json!({"session": "main", "on": false}));
    m.until(&mut c, |s| {
        s.tab(edit.id.as_str()).unwrap().label == "hidden"
    });
    assert_eq!(m.runtime("main").freshness, Freshness::Live);
    m.assert_matches_get(&mut c);
}

#[test]
fn stale_backend_keeps_last_good_catalog() {
    let env = Env::new();
    let _d = env.spawn_daemon();
    let mut c = env.connect();
    let machine = hello_machine(&mut c);
    let mut m = Mirror::watch(&mut c, &machine);
    let before = m.state.clone();
    c.ok(
        "fake.liveness",
        json!({"session": "lite", "state": "stale"}),
    );
    let p = m.next_patch(&mut c);
    assert_eq!(p.upserts.runtimes.len(), 1);
    assert_eq!(p.upserts.runtimes[0].freshness, Freshness::Stale);
    assert!(p.deletes.is_empty(), "entities are kept while stale");
    assert_eq!(m.state.workspaces().count(), before.workspaces().count());
    let lite = m.runtime("lite");
    let ws = m
        .state
        .workspaces()
        .find(|w| w.runtime_id == lite.id)
        .unwrap()
        .id
        .clone();
    let rec = submit(
        &mut c,
        &machine,
        &lite,
        "workspace.rename",
        json!({"workspace_id": ws, "label": "z"}),
    );
    assert_eq!(rec["error"]["code"], "runtime_offline");
    let e = c.err(
        "worktree.list",
        json!({"machine_id": machine, "runtime_id": lite.id, "workspace_id": ws}),
    );
    assert_eq!(code(&e), "runtime_offline");

    c.ok(
        "fake.liveness",
        json!({"session": "lite", "state": "online"}),
    );
    m.until(&mut c, |s| {
        s.runtimes().all(|r| r.freshness == Freshness::Live)
    });
    let p: Value = json!(m.runtime("lite").epoch);
    assert_eq!(p, json!(lite.epoch), "going stale is not a new epoch");
}
