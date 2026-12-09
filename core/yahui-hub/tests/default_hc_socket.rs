//! The hub finds the local herdr-core where herdr-core puts its socket, also
//! in a login without `XDG_RUNTIME_DIR` (every macOS login). Its own test
//! binary: it changes the process environment.

use std::path::PathBuf;

#[test]
fn default_hc_socket_without_runtime_dir_is_beside_the_state() {
    let home = tempfile::tempdir().unwrap();
    // SAFETY: the only test in this binary; nothing else reads the environment.
    unsafe {
        for k in ["HC_SOCKET", "HC_SESSION", "XDG_RUNTIME_DIR", "XDG_CONFIG_HOME", "XDG_STATE_HOME"] {
            std::env::remove_var(k);
        }
        std::env::set_var("HOME", home.path());
    }
    let uid = unsafe { libc::getuid() };
    let run_user = PathBuf::from(format!("/run/user/{uid}"));
    let want = if run_user.is_dir() {
        run_user.join("herdr-core/default.sock")
    } else {
        home.path().join(".local/state/herdr-core/default/default.sock")
    };
    assert_eq!(yahui_hub::discovery::default_hc_socket(), Some(want));
    // The config file's `socket` wins over the runtime/state rule.
    let cfg = home.path().join(".config/herdr-core");
    std::fs::create_dir_all(&cfg).unwrap();
    std::fs::write(cfg.join("config.toml"), "socket = \"/elsewhere/c.sock\"\n").unwrap();
    assert_eq!(yahui_hub::discovery::default_hc_socket(), Some(PathBuf::from("/elsewhere/c.sock")));
}
