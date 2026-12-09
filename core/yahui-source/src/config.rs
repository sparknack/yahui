//! Default locations (XDG base directories).
//!
//! - state:  `$XDG_STATE_HOME/yahui/source`, else `~/.local/state/yahui/source`
//! - cache:  `$XDG_CACHE_HOME/yahui/source`, else `~/.cache/yahui/source`
//! - socket: `$XDG_RUNTIME_DIR/yahui/source.sock`, else `<state>/run/source.sock`

use std::path::{Path, PathBuf};

fn xdg(var: &str) -> Option<PathBuf> {
    std::env::var_os(var)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
}

fn home() -> Result<PathBuf, String> {
    xdg("HOME").ok_or_else(|| "HOME is not set; pass the directories explicitly".to_owned())
}

/// The home directory of the user this source runs as, reported in the
/// catalog snapshot (`home`): `$HOME` (the one the backends use), else the
/// passwd entry of the effective user. `None` when neither gives an absolute
/// UTF-8 path.
pub fn user_home() -> Option<String> {
    xdg("HOME")
        .or_else(passwd_home)
        .and_then(|p| p.into_os_string().into_string().ok())
}

fn passwd_home() -> Option<PathBuf> {
    use std::ffi::CStr;
    use std::os::unix::ffi::OsStrExt;
    let mut buf = vec![0 as libc::c_char; 16 * 1024];
    // SAFETY: an all-zero `passwd` is a valid out-parameter.
    let mut pw: libc::passwd = unsafe { std::mem::zeroed() };
    let mut out: *mut libc::passwd = std::ptr::null_mut();
    // SAFETY: every pointer is valid for the duration of the call and `buf`'s
    // length is passed; on success `out` points at `pw`, whose strings live in `buf`.
    let rc = unsafe {
        libc::getpwuid_r(
            libc::geteuid(),
            &mut pw,
            buf.as_mut_ptr(),
            buf.len(),
            &mut out,
        )
    };
    if rc != 0 || out.is_null() || pw.pw_dir.is_null() {
        return None;
    }
    // SAFETY: `pw_dir` is a NUL-terminated string inside `buf`, still alive.
    let dir = unsafe { CStr::from_ptr(pw.pw_dir) };
    let p = PathBuf::from(std::ffi::OsStr::from_bytes(dir.to_bytes()));
    p.is_absolute().then_some(p)
}

pub fn default_state_dir() -> Result<PathBuf, String> {
    Ok(match xdg("XDG_STATE_HOME") {
        Some(p) => p,
        None => home()?.join(".local/state"),
    }
    .join("yahui/source"))
}

pub fn default_cache_dir() -> Result<PathBuf, String> {
    Ok(match xdg("XDG_CACHE_HOME") {
        Some(p) => p,
        None => home()?.join(".cache"),
    }
    .join("yahui/source"))
}

pub fn default_socket(state_dir: &Path) -> PathBuf {
    match xdg("XDG_RUNTIME_DIR") {
        Some(p) => p.join("yahui/source.sock"),
        None => state_dir.join("run/source.sock"),
    }
}

/// `sun_path` holds 108 bytes including the terminating NUL.
pub const MAX_SOCKET_PATH: usize = 107;

#[cfg(test)]
mod tests {
    #[test]
    fn passwd_home_is_absolute() {
        let p = super::passwd_home().expect("the effective user has a passwd entry");
        assert!(p.is_absolute(), "{}", p.display());
    }
}
