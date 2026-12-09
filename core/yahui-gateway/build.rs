//! The product version and commit of this build, for `--version` and for
//! deciding whether a remote gateway must be replaced (src/remote.rs).
//!
//! `YAHUI_VERSION` (the packaging script sets `0.0.1`; default
//! `0.0.1-dev`) and `YAHUI_COMMIT` (default: `git rev-parse --short=12
//! HEAD` when this is a git checkout, else `unknown`).

use std::process::Command;

fn main() {
    println!("cargo:rerun-if-env-changed=YAHUI_VERSION");
    println!("cargo:rerun-if-env-changed=YAHUI_COMMIT");
    let version = std::env::var("YAHUI_VERSION")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| "0.0.1-dev".into());
    let commit = std::env::var("YAHUI_COMMIT")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .or_else(|| {
            let out = Command::new("git")
                .args(["rev-parse", "--short=12", "HEAD"])
                .output()
                .ok()?;
            out.status
                .success()
                .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_else(|| "unknown".into());
    // When the commit was made (Unix seconds): orders two builds of one
    // product version (src/remote.rs: a machine never goes back to an older
    // gateway). `YAHUI_COMMIT_TIME`, else git, else 0.
    let commit_time = std::env::var("YAHUI_COMMIT_TIME")
        .ok()
        .filter(|v| v.trim().parse::<u64>().is_ok())
        .or_else(|| {
            let out = Command::new("git")
                .args(["log", "-1", "--format=%ct"])
                .output()
                .ok()?;
            out.status
                .success()
                .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
                .filter(|s| s.parse::<u64>().is_ok())
        })
        .unwrap_or_else(|| "0".into());
    println!("cargo:rerun-if-env-changed=YAHUI_COMMIT_TIME");
    println!(
        "cargo:rustc-env=YAHUI_BUILD_COMMIT_TIME={}",
        commit_time.trim()
    );
    println!("cargo:rustc-env=YAHUI_BUILD_VERSION={}", version.trim());
    println!("cargo:rustc-env=YAHUI_BUILD_COMMIT={}", commit.trim());
}
