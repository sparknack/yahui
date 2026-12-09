//! Against a real herdr-core. Ignored by default: building `hc` needs Zig
//! 0.16 and the `vendor/ghostty` submodule of herdr-core
//! (herdr-core `crates/ghostty-vt/build.rs`).
//!
//!   HC_BIN=/path/to/hc cargo test -p hc-client --test live_core -- --ignored
//!
//! Starts a private core (temporary HOME and XDG dirs, its own HC_SESSION and
//! socket), talks to it through `hc connect` (stdio) and through its socket,
//! runs a terminal, lists it, and stops the core.

use std::collections::HashMap;
use std::path::PathBuf;

use hc_client::client::{connect_stdio, connect_unix};
use hc_client::types::{self, methods};
use serde_json::json;

fn hc() -> PathBuf {
    PathBuf::from(std::env::var_os("HC_BIN").expect("set HC_BIN to a built hc binary"))
}

#[tokio::test]
#[ignore = "needs a built hc (HC_BIN); building it needs Zig 0.16 and herdr-core's vendor/ghostty"]
async fn lists_terminals_of_a_private_core() {
    // /tmp, not $TMPDIR: on macOS $TMPDIR is long, and the core's holder
    // sockets beside run/core.sock must fit in sun_path (104 bytes).
    let root = std::path::PathBuf::from(format!("/tmp/yahui-hc-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    for dir in ["home", "state", "config", "run"] {
        std::fs::create_dir_all(root.join(dir)).unwrap();
    }
    let socket = root.join("run/core.sock");
    let command = |args: &[&str]| {
        let mut command = tokio::process::Command::new(hc());
        command
            .args(args)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", root.join("home"))
            .env("XDG_STATE_HOME", root.join("state"))
            .env("XDG_CONFIG_HOME", root.join("config"))
            .env("XDG_RUNTIME_DIR", root.join("run"))
            .env("HC_SESSION", "yahui-spike")
            .env("HC_SOCKET", &socket);
        command
    };

    // `hc connect` starts the core if needed and bridges stdio to it.
    let (client, _child) = connect_stdio(command(&["connect"])).unwrap();
    let hello = client
        .call::<methods::Hello>(&serde_json::from_value(json!({"generation": 1})).unwrap())
        .await
        .unwrap();
    assert_eq!(hello.generation, 1);
    for method in &hello.methods {
        assert!(
            types::METHOD_NAMES.contains(&method.as_str()) || method == "rpc.discover",
            "core offers {method}, which the pinned schema does not describe"
        );
    }

    let run: types::TerminalRunParams = serde_json::from_value(json!({
        "argv": ["sh", "-c", "sleep 30"],
        "labels": {"herdr.space": "s1", "herdr.tab": "s1t1"}
    }))
    .unwrap();
    let started = client.call::<methods::TerminalRun>(&run).await.unwrap();

    let list = types::TerminalListParams {
        all: false,
        labels: HashMap::from([("herdr.space".into(), "s1".into())]),
    };
    let listed = client.call::<methods::TerminalList>(&list).await.unwrap();
    assert!(listed.terminals.iter().any(|t| t.labels.get("herdr.tab").map(String::as_str) == Some("s1t1")));
    let _ = started;

    // The same core through its socket.
    let direct = connect_unix(&socket).await.unwrap();
    let listed = direct.call::<methods::TerminalList>(&list).await.unwrap();
    assert!(!listed.terminals.is_empty());

    let _ = direct
        .call::<methods::ServerStop>(&serde_json::from_value(json!({})).unwrap())
        .await;
    let _ = std::fs::remove_dir_all(&root);
}
