//! The product version, commit and build number of this build, for
//! `--version` and for deciding whether a remote gateway must be replaced
//! (src/remote.rs).
//!
//! `YAHUI_VERSION` (the packaging script sets `0.0.1`; default
//! `0.0.1-dev`), `YAHUI_COMMIT` (default: `git rev-parse --short=12
//! HEAD` when this is a git checkout, else `unknown`) and
//! `YAHUI_BUILD_NUMBER` (default: now, UTC `YYYYMMDD.HHMM`).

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
    // The build number: when this build was made, UTC `YYYYMMDD.HHMM` (the
    // Mac app's CFBundleVersion of the same build, the iPhone's build
    // number). Orders two builds of one product version (src/remote.rs: a
    // machine never goes back to an older gateway). `YAHUI_BUILD_NUMBER`
    // (a packaging script sets one for everything it builds; also for
    // reproducible builds), else now.
    println!("cargo:rerun-if-env-changed=YAHUI_BUILD_NUMBER");
    let build_number = match std::env::var("YAHUI_BUILD_NUMBER") {
        Ok(v) if !v.trim().is_empty() => {
            let v = v.trim().to_owned();
            assert!(
                is_build_number(&v),
                "YAHUI_BUILD_NUMBER must be UTC YYYYMMDD.HHMM, not {v:?}"
            );
            v
        }
        _ => now_utc(),
    };
    println!("cargo:rustc-env=YAHUI_BUILD_NUMBER={build_number}");
    println!("cargo:rustc-env=YAHUI_BUILD_VERSION={}", version.trim());
    println!("cargo:rustc-env=YAHUI_BUILD_COMMIT={}", commit.trim());
}

/// `YYYYMMDD.HHMM`: eight digits, a dot, four digits.
fn is_build_number(v: &str) -> bool {
    let b = v.as_bytes();
    b.len() == 13
        && b[8] == b'.'
        && b.iter()
            .enumerate()
            .all(|(i, c)| i == 8 || c.is_ascii_digit())
}

/// Now as UTC `YYYYMMDD.HHMM`.
fn now_utc() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("the clock is after 1970")
        .as_secs();
    let (days, rest) = (secs / 86_400, secs % 86_400);
    // Days since 1970-01-01 to the civil date (proleptic Gregorian).
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}{m:02}{d:02}.{:02}{:02}",
        rest / 3_600,
        rest % 3_600 / 60
    )
}
