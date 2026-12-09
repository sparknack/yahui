//! Which agents the machine has installed (`Runtime.launchers`): one
//! bounded probe in the kind of shell a new terminal starts (the user's
//! login shell, interactive and as a login shell, so the same startup
//! files run), asking the shell for every agent's executable. An alias or
//! a shell function of that name counts: the shell runs whatever the name
//! means there, as it will when the launch types it.
//!
//! Startup files may print anything, so the probe's own lines are fenced
//! by markers and only `found:NAME` lines between them count. The probe
//! runs in a session of its own (no controlling terminal, nothing it starts
//! can read the source's), with nothing on its input, and is killed with
//! everything it started after [`PROBE_TIMEOUT`].

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::AsyncReadExt;

/// How long one probe may take (startup files included).
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(10);
/// How often the source probes again (also once at start and right after
/// a launch found no such command).
pub const PROBE_EVERY: Duration = Duration::from_secs(600);

const BEGIN: &str = "__yahui_probe_begin__";
const END: &str = "__yahui_probe_end__";

/// The user's login shell: `$SHELL` when it names an executable by an
/// absolute path, else the passwd entry's, else `/bin/sh`.
pub fn login_shell() -> PathBuf {
    let usable = |p: &Path| p.is_absolute() && p.is_file();
    if let Some(s) = std::env::var_os("SHELL").map(PathBuf::from).filter(|p| usable(p)) {
        return s;
    }
    if let Some(s) = passwd_shell().filter(|p| usable(p)) {
        return s;
    }
    PathBuf::from("/bin/sh")
}

fn passwd_shell() -> Option<PathBuf> {
    use std::ffi::CStr;
    use std::os::unix::ffi::OsStrExt;
    let mut buf = vec![0 as libc::c_char; 16 * 1024];
    // SAFETY: an all-zero `passwd` is a valid out-parameter.
    let mut pw: libc::passwd = unsafe { std::mem::zeroed() };
    let mut out: *mut libc::passwd = std::ptr::null_mut();
    // SAFETY: every pointer is valid for the duration of the call and `buf`'s
    // length is passed; on success `out` points at `pw`, whose strings live in `buf`.
    let rc = unsafe { libc::getpwuid_r(libc::geteuid(), &mut pw, buf.as_mut_ptr(), buf.len(), &mut out) };
    if rc != 0 || out.is_null() || pw.pw_shell.is_null() {
        return None;
    }
    // SAFETY: `pw_shell` is a NUL-terminated string inside `buf`, still alive.
    let sh = unsafe { CStr::from_ptr(pw.pw_shell) };
    Some(PathBuf::from(std::ffi::OsStr::from_bytes(sh.to_bytes())))
}

fn is_fish(shell: &Path) -> bool {
    shell.file_name().is_some_and(|n| n == "fish")
}

/// The probe's script for `shell`: the markers around one test per name.
/// Names are the adapters' executables (letters, digits, `-`, `_`), never
/// user input; anything else is left out. The begin marker starts with a
/// newline: startup files (terminal integrations, prompts) may leave
/// output without one, and the marker must still be a line of its own.
pub fn script(shell: &Path, names: &[&str]) -> String {
    let safe = |n: &str| !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    let mut parts = vec![format!("printf '\\n%s\\n' '{BEGIN}'")];
    for n in names.iter().copied().filter(|n| safe(n)) {
        parts.push(if is_fish(shell) {
            format!("type -q {n}; and echo found:{n}")
        } else {
            format!("command -v {n} >/dev/null 2>&1 && echo found:{n}")
        });
    }
    parts.push(format!("echo {END}"));
    parts.join("; ")
}

/// The names found, from the probe's output: `found:NAME` lines between the
/// markers, only names asked for. `None` when the end marker is missing
/// (the probe did not finish).
pub fn parse(out: &str, names: &[&str]) -> Option<Vec<String>> {
    let mut inside = false;
    let mut found = Vec::new();
    for l in out.lines() {
        let l = l.trim();
        if l == BEGIN {
            inside = true;
            found.clear();
        } else if l == END && inside {
            return Some(found);
        } else if inside {
            if let Some(n) = l.strip_prefix("found:") {
                if names.contains(&n) && !found.iter().any(|f| f == n) {
                    found.push(n.to_owned());
                }
            }
        }
    }
    None
}

/// The probe's command for `shell` (`-l -i -c` the [`script`]), in a
/// session of its own, nothing on its input.
pub fn command(shell: &Path, names: &[&str]) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new(shell);
    cmd.args(["-l", "-i", "-c", &script(shell, names)])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    // SAFETY: `setsid` is async-signal-safe and touches no memory of ours.
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    cmd
}

/// Runs one probe in `shell`: the names it found, `None` when it failed
/// (could not start, timed out, no end marker).
pub async fn run(shell: &Path, names: &[&str]) -> Option<Vec<String>> {
    run_command(command(shell, names), shell, names).await
}

async fn run_command(mut cmd: tokio::process::Command, shell: &Path, names: &[&str]) -> Option<Vec<String>> {
    let started = std::time::Instant::now();
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!(shell = %shell.display(), error = %e, "the installed-agent probe could not start");
            return None;
        }
    };
    let pid = child.id();
    let mut stdout = child.stdout.take()?;
    let stderr = child.stderr.take();
    // Only stderr's length is kept (for the log line); its text is dropped.
    let mut err_len = 0u64;
    let read = async {
        let mut out = Vec::new();
        // At most 1 MiB each: startup files may print, the probe's lines are few.
        let mut limited = (&mut stdout).take(1 << 20);
        let out_read = limited.read_to_end(&mut out);
        let err_read = async {
            if let Some(e) = stderr {
                err_len = tokio::io::copy(&mut e.take(1 << 20), &mut tokio::io::sink()).await.unwrap_or(0);
            }
        };
        let _ = tokio::join!(out_read, err_read);
        let status = child.wait().await.ok();
        (out, status)
    };
    let done = tokio::time::timeout(PROBE_TIMEOUT, read).await;
    // The probe's session (its own process group): whatever it started goes too.
    if let Some(pid) = pid.and_then(|p| i32::try_from(p).ok()) {
        // SAFETY: plain syscall; a group that is gone is ESRCH, ignored.
        unsafe {
            libc::kill(-pid, libc::SIGKILL);
        }
    }
    let ms = started.elapsed().as_millis() as u64;
    match done {
        Ok((out, status)) => {
            let found = parse(&String::from_utf8_lossy(&out), names);
            if found.is_none() {
                tracing::warn!(
                    shell = %shell.display(),
                    exit = %exit_word(status),
                    stdout_bytes = out.len(),
                    stderr_bytes = err_len,
                    ms,
                    "the installed-agent probe gave no result"
                );
            }
            found
        }
        Err(_) => {
            tracing::warn!(shell = %shell.display(), ms, "the installed-agent probe timed out");
            None
        }
    }
}

/// How the probe's shell ended, for the log: `0`, `1`, `signal 9`, or
/// `unknown` (not waited for).
fn exit_word(status: Option<std::process::ExitStatus>) -> String {
    use std::os::unix::process::ExitStatusExt;
    match status {
        None => "unknown".into(),
        Some(s) => match (s.code(), s.signal()) {
            (Some(c), _) => c.to_string(),
            (None, Some(sig)) => format!("signal {sig}"),
            (None, None) => "unknown".into(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scripts_per_shell_family() {
        let names = ["claude", "codex", "bad name;rm"];
        assert_eq!(
            script(Path::new("/bin/zsh"), &names),
            "printf '\\n%s\\n' '__yahui_probe_begin__'; command -v claude >/dev/null 2>&1 && echo found:claude; command -v codex >/dev/null 2>&1 && echo found:codex; echo __yahui_probe_end__"
        );
        assert_eq!(
            script(Path::new("/opt/homebrew/bin/fish"), &names[..1]),
            "printf '\\n%s\\n' '__yahui_probe_begin__'; type -q claude; and echo found:claude; echo __yahui_probe_end__"
        );
    }

    #[test]
    fn the_exit_word_says_code_or_signal() {
        use std::os::unix::process::ExitStatusExt;
        assert_eq!(exit_word(Some(std::process::ExitStatus::from_raw(0))), "0");
        assert_eq!(exit_word(Some(std::process::ExitStatus::from_raw(1 << 8))), "1");
        assert_eq!(exit_word(Some(std::process::ExitStatus::from_raw(9))), "signal 9");
        assert_eq!(exit_word(None), "unknown");
    }

    #[test]
    fn only_fenced_lines_of_asked_names_count() {
        let names = ["claude", "codex", "pi"];
        let out = "Last login: today\nfound:pi\n__yahui_probe_begin__\nfound:codex\nnoise found:claude\nfound:omp\nfound:codex\n__yahui_probe_end__\nbye\n";
        assert_eq!(parse(out, &names), Some(vec!["codex".to_owned()]));
        assert_eq!(parse("__yahui_probe_begin__\nfound:pi\n", &names), None, "no end marker: the probe did not finish");
        assert_eq!(parse("__yahui_probe_begin__\n__yahui_probe_end__\n", &names), Some(vec![]));
        // What a startup file left without a newline, then the begin marker
        // on a line of its own (as the script prints it).
        let osc = "\x1b]1337;ShellIntegrationVersion=1\x07";
        assert_eq!(parse(&format!("{osc}\n__yahui_probe_begin__\nfound:pi\n__yahui_probe_end__\n"), &names), Some(vec!["pi".to_owned()]));
        assert_eq!(parse(&format!("{osc}__yahui_probe_begin__\nfound:pi\n__yahui_probe_end__\n"), &names), None, "a marker glued to other output is not a marker");
        assert_eq!(parse(&format!("{osc}\n__yahui_probe_begin__\nfound:pi\n"), &names), None, "no end marker: still no result");
    }

    /// A real probe in `/bin/sh` as a login shell with a home of its own:
    /// an executable on `PATH` and a function from the startup file count,
    /// a missing name does not; what the startup file prints is ignored.
    /// It starts a shell: run on the test machine
    /// (`cargo test -p yahui-source --lib -- --ignored launch::probe`).
    #[tokio::test]
    #[ignore = "starts a shell"]
    async fn a_probe_finds_executables_and_functions() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let exe = bin.join("fake-agent-a");
        std::fs::write(&exe, "#!/bin/sh\nexit 0\n").unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        let home = dir.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        let rc = format!("echo hello from the profile\nPATH=\"{}:$PATH\"; export PATH\nfake_agent_b() {{ :; }}\n", bin.display());
        std::fs::write(home.join(".profile"), &rc).unwrap();
        std::fs::write(home.join(".shrc"), "fake_agent_b() { :; }\n").unwrap();
        let shell = Path::new("/bin/sh");
        let names = ["fake-agent-a", "fake_agent_b", "fake-agent-missing"];
        let mut cmd = command(shell, &names);
        cmd.env_clear().env("HOME", &home).env("ENV", home.join(".shrc")).env("PATH", "/usr/bin:/bin");
        let found = run_command(cmd, shell, &names).await.expect("the probe finished");
        assert_eq!(found, ["fake-agent-a", "fake_agent_b"]);
    }

    /// A probe whose shell startup prints `noise` (no trailing newline) and
    /// then defines an executable on `PATH` and a function; what it found.
    /// `/bin/sh` reads `.profile` (login) and `$ENV` (interactive); zsh
    /// reads `.zprofile` and `.zshrc` from `$ZDOTDIR`.
    async fn probe_after_startup_noise(shell: &Path, noise: &str) -> Option<Vec<String>> {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let exe = bin.join("fake-agent-a");
        std::fs::write(&exe, "#!/bin/sh\nexit 0\n").unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        let home = dir.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        let login = format!("PATH=\"{}:$PATH\"; export PATH\n", bin.display());
        let interactive = format!("fake_agent_b() {{ :; }}\nprintf '%b' '{noise}'\n");
        for f in [".profile", ".zprofile"] {
            std::fs::write(home.join(f), &login).unwrap();
        }
        for f in [".shrc", ".zshrc"] {
            std::fs::write(home.join(f), &interactive).unwrap();
        }
        let names = ["fake-agent-a", "fake_agent_b", "fake-agent-missing"];
        let mut cmd = command(shell, &names);
        cmd.env_clear()
            .env("HOME", &home)
            .env("ZDOTDIR", &home)
            .env("ENV", home.join(".shrc"))
            .env("PATH", "/usr/bin:/bin");
        run_command(cmd, shell, &names).await
    }

    /// Startup output with no trailing newline (a terminal integration's
    /// control sequence, a prompt's text) does not hide the probe's result.
    /// It starts shells: run on the test machine
    /// (`cargo test -p yahui-source --lib -- --ignored launch::probe`).
    #[tokio::test]
    #[ignore = "starts a shell"]
    async fn startup_output_without_a_newline_does_not_hide_the_result() {
        let osc = "\\033]1337;ShellIntegrationVersion=1\\007";
        let text = "starting up> ";
        for shell in ["/bin/sh", "/bin/zsh"] {
            let shell = Path::new(shell);
            if !shell.is_file() {
                continue;
            }
            for noise in [osc, text] {
                let found = probe_after_startup_noise(shell, noise).await;
                assert_eq!(
                    found.as_deref(),
                    Some(&["fake-agent-a".to_owned(), "fake_agent_b".to_owned()][..]),
                    "{} with startup output {noise:?}",
                    shell.display()
                );
            }
        }
    }
}
