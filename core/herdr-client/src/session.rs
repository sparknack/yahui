//! Socket discovery for a Herdr session, following upstream
//! `src/session.rs`, `src/server/socket_paths.rs` and `src/config/io.rs`.
//!
//! A Herdr server has two sockets in its session data directory:
//! `herdr.sock` (JSON API, newline-delimited, one request per connection) and
//! `herdr-client.sock` (the binary client protocol used by ClientShell).
//!
//! The data directory is the Herdr config directory for the default session and
//! `<config>/sessions/<name>` for a named session. The config directory is
//! `$XDG_CONFIG_HOME/herdr`, else `$HOME/.config/herdr` (release builds; debug
//! builds of herdr use `herdr-dev`, see [`APP_DIR_NAME`]).

use std::path::{Path, PathBuf};

/// `HERDR_SOCKET_PATH`: explicit JSON API socket (upstream `api::SOCKET_PATH_ENV_VAR`).
pub const SOCKET_PATH_ENV_VAR: &str = "HERDR_SOCKET_PATH";
/// `HERDR_CLIENT_SOCKET_PATH`: legacy client-socket override, honoured only
/// when `HERDR_SOCKET_PATH` is unset (upstream `CLIENT_SOCKET_PATH_ENV_VAR`).
pub const CLIENT_SOCKET_PATH_ENV_VAR: &str = "HERDR_CLIENT_SOCKET_PATH";
/// `HERDR_SESSION`: active named session (upstream `session::SESSION_ENV_VAR`).
pub const SESSION_ENV_VAR: &str = "HERDR_SESSION";
/// Name upstream treats as "no named session".
pub const DEFAULT_SESSION_NAME: &str = "default";
/// Directory name of a release herdr build (upstream `config::app_dir_name`).
pub const APP_DIR_NAME: &str = "herdr";

const MAX_SESSION_NAME_LEN: usize = 64;

/// The two sockets of one Herdr server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionSockets {
    /// JSON API socket (`herdr.sock`).
    pub api: PathBuf,
    /// Client protocol socket (`herdr-client.sock`).
    pub client: PathBuf,
}

/// Error for an invalid session name (upstream `session::validate_name`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidSessionName(pub String);

impl std::fmt::Display for InvalidSessionName {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for InvalidSessionName {}

/// Upstream `session::validate_name`.
pub fn validate_session_name(name: &str) -> Result<(), InvalidSessionName> {
    let err = |m: &str| Err(InvalidSessionName(m.to_owned()));
    if name.is_empty() {
        return err("session name cannot be empty");
    }
    if name.len() > MAX_SESSION_NAME_LEN {
        return err("session name cannot be longer than 64 bytes");
    }
    if name == "." || name == ".." {
        return err("session name cannot be . or ..");
    }
    if !name
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        return err("session name may only contain ASCII letters, numbers, '.', '_' and '-'");
    }
    Ok(())
}

/// Herdr's config directory from an environment lookup (upstream `config_dir`
/// on non-Windows).
pub fn config_dir_from(env: impl Fn(&str) -> Option<String>) -> PathBuf {
    if let Some(dir) = env("XDG_CONFIG_HOME") {
        return PathBuf::from(dir).join(APP_DIR_NAME);
    }
    match env("HOME") {
        Some(home) => PathBuf::from(home).join(".config").join(APP_DIR_NAME),
        None => std::env::temp_dir().join(APP_DIR_NAME),
    }
}

/// Session data directory (upstream `session::data_dir_for`).
pub fn data_dir_for(config_dir: &Path, session: Option<&str>) -> PathBuf {
    match session {
        Some(name) => config_dir.join("sessions").join(name),
        None => config_dir.to_path_buf(),
    }
}

/// Upstream `derive_client_socket_from_api_socket`: `x/herdr.sock` ->
/// `x/herdr-client.sock`.
pub fn derive_client_socket(api_socket: &Path) -> PathBuf {
    let stem = api_socket
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("herdr");
    let parent = api_socket.parent().unwrap_or_else(|| Path::new(""));
    parent.join(format!("{stem}-client.sock"))
}

/// Normalizes a session name the way upstream does: `default` (and `None`)
/// mean the default session.
fn normalize(name: Option<&str>) -> Result<Option<String>, InvalidSessionName> {
    match name {
        None => Ok(None),
        Some(DEFAULT_SESSION_NAME) => Ok(None),
        Some(name) => {
            validate_session_name(name)?;
            Ok(Some(name.to_owned()))
        }
    }
}

impl SessionSockets {
    /// Both sockets inside an explicit data directory.
    pub fn in_dir(data_dir: impl AsRef<Path>) -> Self {
        let dir = data_dir.as_ref();
        Self {
            api: dir.join("herdr.sock"),
            client: dir.join("herdr-client.sock"),
        }
    }

    /// Explicit paths (tests, unusual setups).
    pub fn explicit(api: impl Into<PathBuf>, client: impl Into<PathBuf>) -> Self {
        Self {
            api: api.into(),
            client: client.into(),
        }
    }

    /// The sockets of a named session (`None` or `"default"` = default
    /// session), as `herdr --session <name>` resolves them: an explicit session
    /// ignores `HERDR_SOCKET_PATH` and `HERDR_CLIENT_SOCKET_PATH`.
    pub fn for_session(session: Option<&str>) -> Result<Self, InvalidSessionName> {
        Self::for_session_with_env(session, |k| std::env::var(k).ok())
    }

    /// [`Self::for_session`] with an injected environment.
    pub fn for_session_with_env(
        session: Option<&str>,
        env: impl Fn(&str) -> Option<String>,
    ) -> Result<Self, InvalidSessionName> {
        let session = normalize(session)?;
        Ok(Self::in_dir(data_dir_for(
            &config_dir_from(env),
            session.as_deref(),
        )))
    }

    /// The sockets a herdr process started without `--session` would use,
    /// resolved from the process environment.
    pub fn from_env() -> Self {
        Self::from_env_with(|k| std::env::var(k).ok())
    }

    /// [`Self::from_env`] with an injected environment.
    ///
    /// Upstream precedence (`session::active_api_socket_path`,
    /// `socket_paths::client_socket_path`, `session::configure_from_args`):
    /// 1. `HERDR_SOCKET_PATH` set: API socket is that path, client socket is
    ///    derived from it (`-client` before `.sock`); `HERDR_SESSION` is ignored.
    /// 2. Otherwise the active session is `HERDR_SESSION` when it is a valid
    ///    name other than `default` (invalid names are ignored), and the API
    ///    socket is in that session's data directory; the client socket is
    ///    `HERDR_CLIENT_SOCKET_PATH` when set, else in the same directory.
    pub fn from_env_with(env: impl Fn(&str) -> Option<String>) -> Self {
        if let Some(api) = env(SOCKET_PATH_ENV_VAR) {
            let api = PathBuf::from(api);
            let client = derive_client_socket(&api);
            return Self { api, client };
        }
        let session = env(SESSION_ENV_VAR)
            .filter(|n| n != DEFAULT_SESSION_NAME)
            .filter(|n| validate_session_name(n).is_ok());
        let dir = data_dir_for(&config_dir_from(&env), session.as_deref());
        let mut sockets = Self::in_dir(dir);
        if let Some(client) = env(CLIENT_SOCKET_PATH_ENV_VAR) {
            sockets.client = PathBuf::from(client);
        }
        sockets
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        move |k| map.get(k).cloned()
    }

    #[test]
    fn default_session_uses_xdg_config_home() {
        let s = SessionSockets::from_env_with(env(&[("XDG_CONFIG_HOME", "/x"), ("HOME", "/h")]));
        assert_eq!(s.api, PathBuf::from("/x/herdr/herdr.sock"));
        assert_eq!(s.client, PathBuf::from("/x/herdr/herdr-client.sock"));
    }

    #[test]
    fn default_session_falls_back_to_home() {
        let s = SessionSockets::from_env_with(env(&[("HOME", "/h")]));
        assert_eq!(s.api, PathBuf::from("/h/.config/herdr/herdr.sock"));
    }

    #[test]
    fn named_session_from_env() {
        let s = SessionSockets::from_env_with(env(&[("HOME", "/h"), ("HERDR_SESSION", "work")]));
        assert_eq!(
            s.api,
            PathBuf::from("/h/.config/herdr/sessions/work/herdr.sock")
        );
        assert_eq!(
            s.client,
            PathBuf::from("/h/.config/herdr/sessions/work/herdr-client.sock")
        );
        // "default" and invalid names mean the default session.
        for name in ["default", "bad/name", ""] {
            let s = SessionSockets::from_env_with(env(&[("HOME", "/h"), ("HERDR_SESSION", name)]));
            assert_eq!(
                s.api,
                PathBuf::from("/h/.config/herdr/herdr.sock"),
                "{name}"
            );
        }
    }

    #[test]
    fn socket_path_override_wins_and_derives_client() {
        let s = SessionSockets::from_env_with(env(&[
            ("HOME", "/h"),
            ("HERDR_SESSION", "work"),
            ("HERDR_SOCKET_PATH", "/tmp/t.sock"),
            ("HERDR_CLIENT_SOCKET_PATH", "/tmp/legacy.sock"),
        ]));
        assert_eq!(s.api, PathBuf::from("/tmp/t.sock"));
        assert_eq!(s.client, PathBuf::from("/tmp/t-client.sock"));
    }

    #[test]
    fn legacy_client_override_without_api_override() {
        let s = SessionSockets::from_env_with(env(&[
            ("HOME", "/h"),
            ("HERDR_CLIENT_SOCKET_PATH", "/tmp/legacy.sock"),
        ]));
        assert_eq!(s.api, PathBuf::from("/h/.config/herdr/herdr.sock"));
        assert_eq!(s.client, PathBuf::from("/tmp/legacy.sock"));
    }

    #[test]
    fn explicit_session_ignores_overrides() {
        let s = SessionSockets::for_session_with_env(
            Some("work"),
            env(&[("HOME", "/h"), ("HERDR_SOCKET_PATH", "/tmp/t.sock")]),
        )
        .unwrap();
        assert_eq!(
            s.api,
            PathBuf::from("/h/.config/herdr/sessions/work/herdr.sock")
        );
        let d =
            SessionSockets::for_session_with_env(Some("default"), env(&[("HOME", "/h")])).unwrap();
        assert_eq!(d.api, PathBuf::from("/h/.config/herdr/herdr.sock"));
        assert!(SessionSockets::for_session_with_env(Some(".."), env(&[])).is_err());
    }

    #[test]
    fn derive_without_extension() {
        assert_eq!(
            derive_client_socket(Path::new("/tmp/custom-api")),
            PathBuf::from("/tmp/custom-api-client.sock")
        );
    }
}
