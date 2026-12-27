//! `session.hello` negotiation and request gating.

mod common;

use common::*;
use serde_json::json;
use std::process::Stdio;

#[test]
fn hello_negotiates_per_protocol() {
    let env = Env::new();
    let _d = env.spawn_daemon();
    let mut c = env.connect();

    // Before hello, everything else is refused.
    let e = c.err("catalog.get", json!({"machine_id": "x"}));
    assert_eq!(e["code"], -32600);

    let r = c.ok(
        "session.hello",
        json!({"protocols": {"catalog": [1, 3], "terminal": [1, 1], "agent": [1, 1], "future": [1, 9]},
               "device_id": "hub-1", "client": {"platform": "hub", "version": "0"}}),
    );
    // catalog: highest common version; terminal 1; agent 1;
    // unknown protocols are ignored.
    assert_eq!(r["protocols"], json!({"catalog": 1, "terminal": 1, "agent": 1}));
    assert!(r["capabilities"].as_array().unwrap().iter().any(|c| c == "agent.watch"));
    assert!(r["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c == "terminal.view"));
    let machine = r["machine_id"].as_str().unwrap();
    assert!(machine.starts_with("m_"));
    assert_eq!(r["gateway_id"], machine);
    assert_eq!(r["role"], "source");
    assert_eq!(r["connection"]["route"], "loopback");
    assert_eq!(r["limits"]["max_message_bytes"], 4 * 1024 * 1024);
    assert!(r["cache_epoch"].as_str().unwrap().starts_with("c_"));

    // A second hello is refused.
    let e = c.err(
        "session.hello",
        json!({"protocols": {"catalog": [1, 1]}, "device_id": "d", "client": {"platform": "p", "version": "0"}}),
    );
    assert_eq!(e["code"], -32600);

    // Unknown method → JSON-RPC method-not-found.
    let e = c.err("no.such.method", json!({}));
    assert_eq!(e["code"], -32601);
    // fake.* exist only because this daemon runs --backend fake.
    c.ok("fake.world", json!({}));

    // Wrong machine → target_stale, naming the right one.
    let e = c.err("catalog.get", json!({"machine_id": "m_other"}));
    assert_eq!(e["code"], -32000);
    assert_eq!(code(&e), "target_stale");
    assert_eq!(e["data"]["details"]["machine_id"], machine);
    let e = c.err(
        "command.get",
        json!({"machine_id": "m_other", "command_id": "x"}),
    );
    assert_eq!(code(&e), "target_stale");

    // Malformed params → invalid params.
    let e = c.err("catalog.get", json!({"machine": machine}));
    assert_eq!(e["code"], -32602);

    c.ok("catalog.get", json!({"machine_id": machine}));
}

/// The hello reply names the version line of the gateway build the source
/// runs in; a debug build takes it from `YAHUI_GATEWAY_TEST_VERSION`.
#[test]
fn hello_names_the_gateway_version() {
    let env = Env::new();
    let _d = env.spawn_daemon();
    let build = concat!(env!("YAHUI_BUILD_VERSION"), " (", env!("YAHUI_BUILD_COMMIT"), ")");
    assert_eq!(env.connect().hello()["gateway_version"], build);

    let env = Env::new();
    let child = env
        .command("source")
        .env("YAHUI_GATEWAY_TEST_VERSION", "9.9.9 (test)")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let _d = Daemon { child: Some(child) };
    wait_for("daemon socket", || std::os::unix::net::UnixStream::connect(&env.socket).ok());
    assert_eq!(env.connect().hello()["gateway_version"], "9.9.9 (test)");
}

#[test]
fn unsupported_catalog_version_gets_no_catalog_protocol() {
    let env = Env::new();
    let _d = env.spawn_daemon();
    let mut c = env.connect();
    let r = c.ok(
        "session.hello",
        json!({"protocols": {"catalog": [7, 9], "terminal": [1, 1]},
               "device_id": "d", "client": {"platform": "p", "version": "0"}}),
    );
    // The terminal protocol is negotiated on its own.
    assert_eq!(r["protocols"], json!({"terminal": 1}));
    let machine = r["machine_id"].as_str().unwrap().to_owned();
    for (m, p) in [
        ("catalog.get", json!({"machine_id": machine})),
        ("catalog.watch", json!({"machine_id": machine})),
        ("watch.close", json!({"watch_id": "w1"})),
        (
            "command.get",
            json!({"machine_id": machine, "command_id": "c"}),
        ),
        (
            "worktree.list",
            json!({"machine_id": machine, "runtime_id": "r", "workspace_id": "w"}),
        ),
        (
            "command.submit",
            json!({"machine_id": machine, "command_id": "c", "kind": "tab.rename",
                   "target": {"runtime_id": "r"}, "preconditions": {"runtime_epoch": "e"},
                   "input": {"tab_id": "t", "label": "x"}}),
        ),
    ] {
        let e = c.err(m, p);
        assert_eq!(code(&e), "protocol_unavailable", "{m}");
    }
    // Other methods are unaffected.
    assert_eq!(c.err("nope", json!({}))["code"], -32601);

    // A client that offers no catalog at all is treated the same way.
    let mut c2 = env.connect();
    let r = c2.ok(
        "session.hello",
        json!({"protocols": {"terminal": [1, 1]}, "device_id": "d", "client": {"platform": "p", "version": "0"}}),
    );
    assert_eq!(r["protocols"], json!({"terminal": 1}));
    assert_eq!(
        code(&c2.err("catalog.get", json!({"machine_id": machine}))),
        "protocol_unavailable"
    );

    // Without the terminal protocol, terminal.view.* are refused (before any
    // other check).
    let mut c3 = env.connect();
    let r = c3.ok(
        "session.hello",
        json!({"protocols": {"catalog": [1, 1], "terminal": [5, 6]}, "device_id": "d", "client": {"platform": "p", "version": "0"}}),
    );
    assert_eq!(r["protocols"], json!({"catalog": 1}));
    for (m, p) in [
        (
            "terminal.view.open",
            json!({"machine_id": machine, "runtime_epoch": "e", "tab_id": "t", "cols": 80, "rows": 24, "theme": {"appearance": "light", "foreground": "#24292f", "background": "#ffffff"}}),
        ),
        (
            "terminal.view.send",
            json!({"view_id": "s", "seq": "1", "source_epoch": "e", "input": {"type": "focus", "focused": true}}),
        ),
        ("terminal.view.close", json!({"view_id": "s"})),
    ] {
        assert_eq!(code(&c3.err(m, p)), "protocol_unavailable", "{m}");
    }
}

#[test]
fn malformed_frames_get_parse_errors() {
    let env = Env::new();
    let _d = env.spawn_daemon();
    let mut c = env.connect();
    c.hello();
    // Not JSON: parse error with a null id; the connection stays usable.
    let mut raw = std::os::unix::net::UnixStream::connect(&env.socket).unwrap();
    use std::io::Write;
    raw.write_all(&yahui_protocol::frame::encode_frame(b"{nope").unwrap())
        .unwrap();
    let frame = yahui_protocol::frame::read_frame(&mut raw)
        .unwrap()
        .unwrap();
    let v: serde_json::Value = serde_json::from_slice(&frame).unwrap();
    assert_eq!(v["id"], serde_json::Value::Null);
    assert_eq!(v["error"]["code"], -32700);
    let hello = serde_json::json!({"jsonrpc": "2.0", "id": "h", "method": "session.hello",
        "params": {"protocols": {"catalog": [1, 1]}, "device_id": "d", "client": {"platform": "p", "version": "0"}}});
    raw.write_all(
        &yahui_protocol::frame::encode_frame(&serde_json::to_vec(&hello).unwrap()).unwrap(),
    )
    .unwrap();
    let frame = yahui_protocol::frame::read_frame(&mut raw)
        .unwrap()
        .unwrap();
    let v: serde_json::Value = serde_json::from_slice(&frame).unwrap();
    assert_eq!(v["id"], "h");
    assert_eq!(v["result"]["protocols"]["catalog"], 1);
    // The other connection is unaffected.
    c.ok("fake.world", serde_json::json!({}));
}
