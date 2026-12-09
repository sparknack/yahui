//! `yahui-gateway herdr-status`: is this OS user's Herdr there?
//!
//! Yahui supports Herdr's **default session** only: one per OS user, its API
//! socket at `<config dir>/herdr.sock` (`$XDG_CONFIG_HOME/herdr`, else
//! `~/.config/herdr`), resolved exactly as `herdr` without `--session`
//! resolves it (herdr-client `SessionSockets::for_session(None)`;
//! `HERDR_SESSION` and `HERDR_SOCKET_PATH` are ignored on purpose). Prints
//! one JSON object; the app and `machines add` (over ssh) read it. Yahui
//! never installs or starts Herdr.

use serde_json::{json, Value};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    /// A Herdr server answers on the default socket.
    Running,
    /// Installed (an executable was found) but nothing answers.
    NotRunning,
    /// Neither a server nor an executable.
    NotInstalled,
}

impl State {
    pub fn word(&self) -> &'static str {
        match self {
            State::Running => "running",
            State::NotRunning => "not_running",
            State::NotInstalled => "not_installed",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Status {
    pub state: State,
    pub socket: PathBuf,
    /// The `herdr` executable found, if any.
    pub executable: Option<PathBuf>,
    /// The socket file exists but nothing answers (a crashed server).
    pub stale_socket: bool,
}

impl Status {
    pub fn to_json(&self) -> Value {
        json!({
            "state": self.state.word(),
            "session": "default",
            "socket": self.socket,
            "executable": self.executable,
            "stale_socket": self.stale_socket,
        })
    }
}

fn is_executable(p: &Path) -> bool {
    std::fs::metadata(p)
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

/// Where `herdr` may be installed: `PATH` (a GUI app's or an ssh command's
/// PATH is short), then the usual places of its installers (the install
/// script's `~/.local/bin`, Homebrew, cargo, mise, nix).
pub(crate) fn find_herdr(path: Option<&str>, home: Option<&Path>) -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = path
        .unwrap_or_default()
        .split(':')
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .collect();
    if let Some(h) = home {
        for d in [
            ".local/bin",
            ".cargo/bin",
            "bin",
            ".nix-profile/bin",
            ".local/share/mise/shims",
        ] {
            dirs.push(h.join(d));
        }
    }
    for d in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"] {
        dirs.push(PathBuf::from(d));
    }
    dirs.into_iter()
        .map(|d| d.join("herdr"))
        .find(|p| is_executable(p))
}

/// The status from this process's environment.
pub fn status() -> Status {
    let sockets = herdr_client::SessionSockets::for_session(None)
        .expect("the default session is always a valid name");
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let path = std::env::var("PATH").ok();
    probe(&sockets.api, path.as_deref(), home.as_deref())
}

pub fn probe(socket: &Path, path: Option<&str>, home: Option<&Path>) -> Status {
    let exists = std::fs::symlink_metadata(socket).is_ok();
    let answers = exists && connects(socket, Duration::from_secs(2));
    let executable = find_herdr(path, home);
    let state = if answers {
        State::Running
    } else if executable.is_some() {
        State::NotRunning
    } else {
        State::NotInstalled
    };
    Status {
        state,
        socket: socket.to_owned(),
        executable,
        stale_socket: exists && !answers,
    }
}

fn connects(socket: &Path, timeout: Duration) -> bool {
    let (tx, rx) = std::sync::mpsc::channel();
    let p = socket.to_owned();
    std::thread::spawn(move || {
        let _ = tx.send(std::os::unix::net::UnixStream::connect(&p).is_ok());
    });
    rx.recv_timeout(timeout).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn running_not_running_and_not_installed() {
        let _spawns = crate::SPAWN_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let t = tempfile::tempdir().unwrap();
        let sock = t.path().join("herdr.sock");
        let empty = t.path().join("empty-path");
        std::fs::create_dir(&empty).unwrap();
        let p = empty.to_str().unwrap().to_owned();
        // Nothing at all (and no home to look in).
        let s = probe(&sock, Some(&p), Some(&empty));
        if s.executable.is_none() {
            assert_eq!(s.state, State::NotInstalled);
        }
        // An executable on PATH, no server.
        let bin = t.path().join("bin");
        std::fs::create_dir(&bin).unwrap();
        std::fs::write(bin.join("herdr"), "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(bin.join("herdr"), std::fs::Permissions::from_mode(0o755))
            .unwrap();
        let s = probe(&sock, bin.to_str(), Some(&empty));
        assert_eq!(s.state, State::NotRunning);
        assert_eq!(s.executable.as_deref(), Some(bin.join("herdr").as_path()));
        assert!(!s.stale_socket);
        // A server answers.
        let l = std::os::unix::net::UnixListener::bind(&sock).unwrap();
        let s = probe(&sock, bin.to_str(), Some(&empty));
        assert_eq!(s.state, State::Running);
        // The server is gone, its socket left behind.
        drop(l);
        let s = probe(&sock, bin.to_str(), Some(&empty));
        assert_eq!(s.state, State::NotRunning);
        assert!(s.stale_socket);
        assert_eq!(s.to_json()["state"], "not_running");
    }

    #[test]
    fn the_default_session_ignores_herdr_session() {
        // for_session(None) is the default session whatever HERDR_SESSION says.
        let a = herdr_client::SessionSockets::for_session_with_env(None, |k| match k {
            "HOME" => Some("/home/u".into()),
            "HERDR_SESSION" => Some("work".into()),
            _ => None,
        })
        .unwrap();
        assert_eq!(a.api, PathBuf::from("/home/u/.config/herdr/herdr.sock"));
    }
}
