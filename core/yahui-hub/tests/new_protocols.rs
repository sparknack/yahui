//! The four protocols added last (`files`, `git`, `forward`, `attachment`;
//! docs/01-overview/01.04–01.07) against callers they must refuse or
//! limit: a view-only device, a read caller at the source itself (the
//! source checks again behind the hub), and peers that lack a protocol (an
//! older source, an older client): every call ends with an answer
//! (`forbidden`, `protocol_unavailable`), never a hang.

mod common;

use common::*;
use serde_json::{json, Value};
use std::os::unix::net::UnixStream;
use std::time::Duration;
use yahui_client::{ConnectOptions, Connection};
use yahui_protocol::files::FileScope;
use yahui_protocol::frame::{read_frame, write_frame};
use yahui_protocol::version::supported_ranges;
use yahui_protocol::MachineId;

/// Bounds every call of this file: an answer, not a hang.
const ANSWER: Duration = Duration::from_secs(15);

const NEW: [&str; 4] = ["files", "git", "forward", "attachment"];

fn target() -> Value {
    json!({"terminal_id": "t_x", "conversation_id": "conv_x", "binding_token": "bt_x"})
}

/// One request per method of `forward` and `attachment` (params valid in
/// shape, so only the permission can refuse them).
fn write_methods(m: &str) -> Vec<(&'static str, Value)> {
    let att = "att_aaaaaaaaaaaaaaaaaaaaaaaaaa";
    vec![
        ("forward.probe", json!({"machine_id": m, "port": 1})),
        (
            "forward.connect",
            json!({"machine_id": m, "port": 1, "stream_id": 7}),
        ),
        (
            "attachment.begin",
            json!({"machine_id": m, "target": target(), "name": "a.txt", "size": 1, "sha256": "ab".repeat(32)}),
        ),
        (
            "attachment.write",
            json!({"machine_id": m, "attachment_id": att, "offset": 0, "stream_id": 8}),
        ),
        (
            "attachment.finish",
            json!({"machine_id": m, "attachment_id": att}),
        ),
        (
            "attachment.abort",
            json!({"machine_id": m, "attachment_id": att}),
        ),
        (
            "attachment.reference",
            json!({"machine_id": m, "target": target(), "path": "/etc/hostname"}),
        ),
    ]
}

async fn answer(c: &Connection, method: &str, params: Value) -> Result<Value, String> {
    match tokio::time::timeout(ANSWER, c.request(method, params)).await {
        Err(_) => panic!("{method}: no answer in {ANSWER:?}"),
        Ok(Ok(v)) => Ok(v),
        Ok(Err(e)) => Err(e.code().unwrap_or_else(|| e.to_string())),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_view_only_device_against_every_new_method() {
    let w = World::new();
    let base = std::fs::canonicalize(w.root()).unwrap();
    let proj = base.join("proj");
    std::fs::create_dir_all(&proj).unwrap();
    std::fs::write(proj.join("a.txt"), "hello\n").unwrap();
    let a = w.source("A").start();
    let b = w.source("B").start();
    let ha = w.hub("HA", &a, &[&b]).start();
    let ro_inv = ha.device("phone", "read");
    let ctl_inv = ha.device("mac", "control");
    let ro = client(vec![ro_inv.clone()]);
    wait_machines(&ro, &[a.machine_id(), b.machine_id()]).await;
    let mb = MachineId::from(b.machine_id());
    b.apply(
        "workspace.create",
        json!({"folder": proj.to_str().unwrap()}),
    );
    ro.watch_catalog(&mb);
    let v = wait_catalog(&ro, &b.machine_id(), "the workspace", |v| {
        ws_label(&v.state, "proj")
    })
    .await;
    let ws = v
        .state
        .workspaces()
        .find(|w| w.label == "proj")
        .unwrap()
        .id
        .clone();

    // The hello lists what each device may call: files and git for both,
    // forward and attachment for control only.
    let (rc, _n1) = Connection::connect(&ro_inv, &ConnectOptions::default())
        .await
        .unwrap();
    let (cc, _n2) = Connection::connect(&ctl_inv, &ConnectOptions::default())
        .await
        .unwrap();
    let has = |caps: &[String], prefix: &str| caps.iter().any(|m| m.starts_with(prefix));
    let (rcaps, ccaps) = (rc.hello_capabilities(), cc.hello_capabilities());
    for p in ["files.", "git."] {
        assert!(
            has(&rcaps, p) && has(&ccaps, p),
            "{p}: {rcaps:?} / {ccaps:?}"
        );
    }
    for p in ["forward.", "attachment."] {
        assert!(!has(&rcaps, p), "a read device is offered {p}: {rcaps:?}");
        assert!(has(&ccaps, p), "a control device lacks {p}: {ccaps:?}");
    }

    // files and git: answered for a read device inside a workspace.
    let scope = FileScope::Workspace {
        workspace_id: ws.clone(),
    };
    let l = tokio::time::timeout(ANSWER, ro.files_list(&mb, &scope, "", None, None))
        .await
        .unwrap()
        .unwrap();
    assert!(l.dirs[0].entries.iter().any(|e| e.name == "a.txt"));
    let r = answer(
        &rc,
        "files.read",
        json!({"machine_id": mb, "scope": scope, "path": "a.txt"}),
    )
    .await
    .unwrap();
    assert!(r.to_string().contains("hello"), "{r}");
    // Not a repository: git answers (with its own word), not `forbidden`.
    match answer(&rc, "git.status", json!({"machine_id": mb, "scope": scope})).await {
        Ok(_) => {}
        Err(code) => assert_ne!(code, "forbidden"),
    }
    // A link outside every workspace root: control only.
    let e = answer(
        &rc,
        "files.stat",
        json!({"machine_id": mb, "path": "/etc/hostname",
        "scope": FileScope::Link {
            terminal_id: v.state.terminals().next().map(|t| t.id.clone()),
            conversation_id: None,
        }}),
    )
    .await
    .unwrap_err();
    assert_eq!(e, "forbidden");

    // forward and attachment: every method refused by the hub.
    for (m, p) in write_methods(mb.as_str()) {
        let e = answer(&rc, m, p).await.unwrap_err();
        assert_eq!(e, "forbidden", "{m}");
    }
}

/// A raw connection to a source's own socket, sending requests as a hub
/// does on behalf of a device (`caller`).
fn source_call(sock: &std::path::Path, method: &str, params: Value, caller: Value) -> Value {
    let mut s = UnixStream::connect(sock).unwrap();
    s.set_read_timeout(Some(ANSWER)).unwrap();
    let send = |s: &mut UnixStream, v: Value| {
        write_frame(s, &serde_json::to_vec(&v).unwrap()).unwrap();
    };
    send(
        &mut s,
        json!({"jsonrpc": "2.0", "id": "h", "method": "session.hello", "params": {
            "protocols": supported_ranges(), "device_id": "hub",
            "client": {"platform": "test", "version": "0"}}}),
    );
    send(
        &mut s,
        json!({"jsonrpc": "2.0", "id": "x", "method": method, "params": params, "caller": caller}),
    );
    loop {
        let f = read_frame(&mut s)
            .unwrap_or_else(|e| panic!("{method}: {e}"))
            .expect("the source closed");
        let v: Value = match serde_json::from_slice(&f) {
            Ok(v) => v,
            Err(_) => continue,
        };
        if v["id"] == "x" {
            return v;
        }
    }
}

#[test]
fn the_source_refuses_a_read_caller_by_itself() {
    let w = World::new();
    let a = w.source("A").start();
    let m = a.machine_id();
    let sock = w.root().join("src-A/run/s.sock");
    // Local callers (the hub's owner socket on this machine), so that
    // only the permission differs.
    let read = json!({"client_id": "c_1", "permission": "read", "device": "dev_r", "local": true});
    let control =
        json!({"client_id": "c_2", "permission": "control", "device": "dev_c", "local": true});
    for (method, p) in write_methods(&m) {
        let v = source_call(&sock, method, p.clone(), read.clone());
        assert_eq!(v["error"]["data"]["code"], "forbidden", "{method}: {v}");
        assert!(
            v["error"]["message"]
                .as_str()
                .unwrap()
                .contains("control permission"),
            "{method}: {v}"
        );
        // The same request from a control caller gets past the permission
        // (to its own answer about the made-up ids and ports).
        let v = source_call(&sock, method, p, control.clone());
        let msg = v["error"]["message"].as_str().unwrap_or_default();
        assert!(!msg.contains("control permission"), "{method}: {v}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn peers_without_the_new_protocols_answer_protocol_unavailable() {
    let w = World::new();
    let base = std::fs::canonicalize(w.root()).unwrap();
    let a = w.source("A").start();
    // A source from before the four protocols.
    let mut old_ranges = supported_ranges();
    for p in NEW {
        old_ranges.remove(p);
    }
    let old = w
        .source_env(
            "O",
            &[(
                "YAHUI_TEST_SOURCE_PROTOCOLS",
                &serde_json::to_string(&old_ranges).unwrap(),
            )],
        )
        .start();
    let ha = w.hub("HA", &a, &[&old]).start();
    let inv = ha.device("mac", "control");
    let cl = client(vec![inv.clone()]);
    wait_machines(&cl, &[a.machine_id(), old.machine_id()]).await;
    let om = MachineId::from(old.machine_id());
    let am = MachineId::from(a.machine_id());

    // The machine is listed without them; the library says so.
    let mv = cl.machine(&om).unwrap();
    for p in NEW {
        assert!(!mv.routes[0].protocols.contains_key(p), "{p}: {mv:?}");
    }
    let scope = FileScope::Link {
        terminal_id: None,
        conversation_id: None,
    };
    let e = tokio::time::timeout(
        ANSWER,
        cl.files_list(&om, &scope, base.to_str().unwrap(), None, None),
    )
    .await
    .expect("files: an answer")
    .unwrap_err();
    assert_eq!(e.code().as_deref(), Some("protocol_unavailable"), "{e}");
    let e = tokio::time::timeout(ANSWER, cl.git_status(&om, &scope, None, None))
        .await
        .expect("git: an answer")
        .unwrap_err();
    assert_eq!(e.code().as_deref(), Some("protocol_unavailable"), "{e}");
    let e = tokio::time::timeout(ANSWER, cl.forward_open(&om, 1, None))
        .await
        .expect("forward: an answer")
        .unwrap_err();
    assert_eq!(e.code(), "protocol_unavailable", "{e}");
    let target: yahui_protocol::attachment::AttachmentTarget =
        serde_json::from_value(target()).unwrap();
    let e = tokio::time::timeout(
        ANSWER,
        cl.attach(
            &om,
            target,
            yahui_client::AttachmentSource::Bytes {
                name: "a.txt".into(),
                data: std::sync::Arc::new(b"x".to_vec()),
            },
        )
        .wait(),
    )
    .await
    .expect("attachment: an answer")
    .unwrap_err();
    assert_eq!(e.code(), "protocol_unavailable", "{e}");

    // Raw requests, every method, to the old machine.
    let (raw, _n) = Connection::connect(&inv, &ConnectOptions::default())
        .await
        .unwrap();
    let mut all = write_methods(om.as_str());
    for (m, p) in [
        (
            "files.list",
            json!({"machine_id": om, "scope": scope, "path": "/"}),
        ),
        (
            "files.stat",
            json!({"machine_id": om, "scope": scope, "path": "/"}),
        ),
        (
            "files.resolve",
            json!({"machine_id": om, "scope": scope, "path": "/"}),
        ),
        (
            "files.read",
            json!({"machine_id": om, "scope": scope, "path": "/"}),
        ),
        (
            "files.watch",
            json!({"machine_id": om, "scope": scope, "path": "/"}),
        ),
        ("git.status", json!({"machine_id": om, "scope": scope})),
        (
            "git.diff",
            json!({"machine_id": om, "scope": scope, "path": "a"}),
        ),
        ("git.watch", json!({"machine_id": om, "scope": scope})),
    ] {
        all.push((m, p));
    }
    for (m, p) in all {
        let e = answer(&raw, m, p).await.unwrap_err();
        assert_eq!(e, "protocol_unavailable", "{m}");
    }

    // An older client (its hello lists none of them) with a new hub and
    // source: the same answer, for a machine that has them all.
    let (oldc, _n) = Connection::connect(
        &inv,
        &ConnectOptions {
            ranges: old_ranges,
            ..ConnectOptions::default()
        },
    )
    .await
    .unwrap();
    for (m, p) in write_methods(am.as_str()).into_iter().chain([
        (
            "files.list",
            json!({"machine_id": am, "scope": scope, "path": "/"}),
        ),
        ("git.status", json!({"machine_id": am, "scope": scope})),
    ]) {
        let e = answer(&oldc, m, p).await.unwrap_err();
        assert_eq!(e, "protocol_unavailable", "{m}");
    }
}
