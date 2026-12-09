//! Where the core's socket is, found the way herdr-core does it
//! (`crates/herdr-core/src/paths.rs` `Paths::from_env`,
//! `platform/unix.rs` `data_dirs` and `endpoints`):
//!
//! 1. `HC_SOCKET`;
//! 2. else `socket` in `$XDG_CONFIG_HOME/herdr-core/config.toml`
//!    (default `~/.config/herdr-core/config.toml`);
//! 3. else `<runtime dir>/herdr-core/<HC_SESSION>.sock`, the runtime dir being
//!    `$XDG_RUNTIME_DIR`, else `/run/user/<uid>` when it exists, else the
//!    state dir `$XDG_STATE_HOME/herdr-core/<session>` (default
//!    `~/.local/state/...`), with no `herdr-core` subfolder.
//!
//! `HC_SESSION` is trimmed and defaults to `default`.

use std::path::PathBuf;

/// Environment lookups, so tests can supply their own.
pub trait Env {
    fn var(&self, key: &str) -> Option<String>;
}

pub struct ProcessEnv;

impl Env for ProcessEnv {
    fn var(&self, key: &str) -> Option<String> {
        std::env::var(key).ok()
    }
}

impl Env for std::collections::HashMap<String, String> {
    fn var(&self, key: &str) -> Option<String> {
        self.get(key).cloned()
    }
}

pub fn session_name(env: &dyn Env) -> Result<String, String> {
    let raw = env.var("HC_SESSION");
    let name = raw.as_deref().map(str::trim).filter(|s| !s.is_empty()).unwrap_or("default");
    if name == "." || name == ".." || name.chars().any(|c| c.is_control() || r#"/\:*?"<>|"#.contains(c)) {
        return Err(format!("HC_SESSION {name:?} can't be a folder name"));
    }
    Ok(name.to_owned())
}

/// The core's socket for this environment.
pub fn socket_path(env: &dyn Env) -> Result<PathBuf, String> {
    let session = session_name(env)?;
    let nonempty = |k: &str| env.var(k).filter(|v| !v.is_empty());
    let home = PathBuf::from(nonempty("HOME").unwrap_or_else(|| "/".into()));
    let state_home = nonempty("XDG_STATE_HOME").map_or_else(|| home.join(".local/state"), PathBuf::from);
    let config_home = nonempty("XDG_CONFIG_HOME").map_or_else(|| home.join(".config"), PathBuf::from);
    if let Some(socket) = nonempty("HC_SOCKET") {
        return Ok(PathBuf::from(socket));
    }
    if let Some(socket) = config_socket(&config_home.join("herdr-core").join("config.toml")) {
        return Ok(PathBuf::from(socket));
    }
    let state = state_home.join("herdr-core").join(&session);
    let run = nonempty("XDG_RUNTIME_DIR").map(PathBuf::from).or_else(|| {
        // SAFETY: getuid has no preconditions.
        let uid = unsafe { libc::getuid() };
        Some(PathBuf::from(format!("/run/user/{uid}"))).filter(|p| p.is_dir())
    });
    let dir = run.map_or(state, |r| r.join("herdr-core"));
    Ok(dir.join(format!("{session}.sock")))
}

/// `socket = "..."` from herdr-core's config.toml (a top-level string key).
fn config_socket(path: &std::path::Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            break;
        }
        let Some(rest) = line.strip_prefix("socket") else { continue };
        let Some(value) = rest.trim_start().strip_prefix('=') else { continue };
        let value = value.trim();
        let quoted = value.strip_prefix('"').and_then(|v| v.split('"').next()).or_else(|| value.strip_prefix('\'').and_then(|v| v.split('\'').next()));
        return quoted.map(str::to_owned).filter(|s| !s.is_empty());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn env(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn socket_rules() {
        assert_eq!(socket_path(&env(&[("HC_SOCKET", "/x/c.sock"), ("HOME", "/h")])).unwrap(), PathBuf::from("/x/c.sock"));
        assert_eq!(
            socket_path(&env(&[("XDG_RUNTIME_DIR", "/run/u"), ("HC_SESSION", " dev "), ("HOME", "/h")])).unwrap(),
            PathBuf::from("/run/u/herdr-core/dev.sock")
        );
        assert!(socket_path(&env(&[("HC_SESSION", "a/b")])).is_err());
        let dir = std::env::temp_dir().join(format!("hcb-paths-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("herdr-core")).unwrap();
        std::fs::write(dir.join("herdr-core/config.toml"), "# x\nsocket = \"/s/core.sock\"\n[other]\n").unwrap();
        let cfg = dir.to_string_lossy().into_owned();
        assert_eq!(
            socket_path(&env(&[("XDG_CONFIG_HOME", &cfg), ("XDG_RUNTIME_DIR", "/run/u")])).unwrap(),
            PathBuf::from("/s/core.sock")
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A login without `XDG_RUNTIME_DIR` (every macOS login, some SSH
    /// logins): the socket sits beside the state, as herdr-core puts it.
    #[test]
    fn without_a_runtime_dir_the_socket_is_beside_the_state() {
        // SAFETY: getuid has no preconditions.
        let run_user = PathBuf::from(format!("/run/user/{}", unsafe { libc::getuid() }));
        let want = |state: &str| {
            if run_user.is_dir() {
                run_user.join("herdr-core/default.sock")
            } else {
                PathBuf::from(state).join("herdr-core/default/default.sock")
            }
        };
        let home = "/nonexistent-home-for-test";
        assert_eq!(socket_path(&env(&[("HOME", home)])).unwrap(), want(&format!("{home}/.local/state")));
        assert_eq!(
            socket_path(&env(&[("HOME", home), ("XDG_STATE_HOME", "/st"), ("XDG_RUNTIME_DIR", "")])).unwrap(),
            want("/st")
        );
    }
}
