//! `yahui-gateway machines herdr-profiles`: the ssh machines this Mac's
//! Herdr has saved ("machine profiles"), so the app can offer them in Add
//! Machine with one click.
//!
//! Read only, through Herdr's documented CLI: `herdr machine list --json`
//! (rows `id`, `label`, `target`, `session`, `enabled`, `selected`; see
//! Herdr's docs, "Connecting machines"). Herdr's catalog file is never
//! read or written by Yahui. A one-time import list: the app reads it when
//! the sheet opens (and on Refresh); nothing is synced either way. When
//! Herdr is not installed, the command fails or prints something else, the
//! list is empty (the app then shows no such section).

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// One saved machine as Herdr lists it (the fields Yahui uses).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    #[serde(default)]
    pub id: String,
    pub label: String,
    pub target: String,
    /// Herdr's session on the remote; Yahui supports `default` only.
    pub session: String,
    /// Disabled in Herdr only means Herdr does not connect to it.
    #[serde(default = "yes")]
    pub enabled: bool,
}

fn yes() -> bool {
    true
}

/// Herdr's `machine list --json` output; rows that do not parse (a future
/// shape, an empty label or target) are left out rather than failing all.
pub fn parse(text: &str) -> Vec<Profile> {
    let Ok(rows) = serde_json::from_str::<Vec<serde_json::Value>>(text.trim()) else {
        return Vec::new();
    };
    rows.into_iter()
        .filter_map(|r| serde_json::from_value::<Profile>(r).ok())
        .filter(|p| !p.label.trim().is_empty() && !p.target.trim().is_empty())
        .collect()
}

/// The `herdr` this Mac's user runs (the same search as `herdr-status`).
fn herdr() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let path = std::env::var("PATH").ok();
    crate::herdr_status::find_herdr(path.as_deref(), home.as_deref())
}

/// Runs `herdr machine list --json` (at most a few seconds; a pane's
/// `HERDR_*` variables removed, so Herdr resolves its own default paths).
pub fn read() -> Vec<Profile> {
    let Some(exe) = herdr() else {
        return Vec::new();
    };
    let mut cmd = Command::new(exe);
    cmd.args(["machine", "list", "--json"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    for (k, _) in std::env::vars_os() {
        if k.to_string_lossy().starts_with("HERDR_") {
            cmd.env_remove(&k);
        }
    }
    let Ok(mut child) = cmd.spawn() else {
        return Vec::new();
    };
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match child.try_wait() {
            Ok(Some(st)) if st.success() => break,
            Ok(Some(_)) | Err(_) => return Vec::new(),
            Ok(None) if Instant::now() > deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Vec::new();
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
        }
    }
    let mut out = String::new();
    if let Some(mut s) = child.stdout.take() {
        use std::io::Read;
        let _ = s.read_to_string(&mut out);
    }
    parse(&out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn herdrs_rows_are_read() {
        let text = r#"[
          {"id": "0123456789abcdef0123456789abcdef", "label": "Build box", "target": "me@build",
           "session": "default", "enabled": true, "selected": false},
          {"id": "fedcba9876543210fedcba9876543210", "label": "workbox/agents", "target": "ssh://me@work:2222",
           "session": "agents", "enabled": false, "selected": false}
        ]"#;
        let p = parse(text);
        assert_eq!(p.len(), 2);
        assert_eq!(p[0].label, "Build box");
        assert_eq!(p[0].target, "me@build");
        assert_eq!(p[0].session, "default");
        assert!(p[0].enabled);
        assert_eq!(p[1].target, "ssh://me@work:2222");
        assert_eq!(p[1].session, "agents");
        assert!(!p[1].enabled);
    }

    #[test]
    fn nothing_saved_or_something_else_is_an_empty_list() {
        assert!(parse("[]").is_empty());
        assert!(parse("").is_empty());
        assert!(parse("No saved SSH machines.").is_empty());
        assert!(parse(r#"{"error": "x"}"#).is_empty());
    }

    #[test]
    fn a_row_of_another_shape_is_left_out_not_the_list() {
        let text = r#"[
          {"label": "ok", "target": "h", "session": "default"},
          {"label": "", "target": "h2", "session": "default"},
          {"label": "no target", "session": "default"},
          {"label": "extra", "target": "h3", "session": "default", "enabled": true, "future": 1}
        ]"#;
        let p = parse(text);
        assert_eq!(
            p.iter().map(|x| x.label.as_str()).collect::<Vec<_>>(),
            ["ok", "extra"]
        );
        assert!(p[0].enabled, "enabled defaults to true");
    }
}
