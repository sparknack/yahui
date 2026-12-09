//! `yahui-gateway bridge`: stdin/stdout ↔ the source's local socket.
//!
//! A pure byte copy with no parsing and no state (architecture §9.1). When
//! nothing listens on the socket it starts the daemon detached (double fork +
//! `setsid`, stdio away from the SSH session, stderr appended to
//! `<state-dir>/source.log`) and waits for the socket to accept. It exits
//! when either side closes: stdin EOF half-closes the socket and the bridge
//! exits once the daemon closes its side; socket EOF or any write error ends
//! the bridge at once.

use crate::{DaemonArgs, Resolved};
use std::fs::OpenOptions;
use std::io::{self, Read, Write};
use std::mem::ManuallyDrop;
use std::net::Shutdown;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::os::unix::io::FromRawFd;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::process::{Command, ExitCode, Stdio};
use std::time::{Duration, Instant};

fn fail(msg: impl std::fmt::Display) -> ExitCode {
    eprintln!("yahui-gateway bridge: {msg}");
    ExitCode::FAILURE
}

pub fn run(args: &DaemonArgs, start_timeout: Duration) -> ExitCode {
    let r = match args.resolve() {
        Ok(r) => r,
        Err(e) => return fail(e),
    };
    let stream = match UnixStream::connect(&r.socket) {
        Ok(s) => s,
        Err(_) => {
            if let Err(e) = start_daemon(args, &r) {
                return fail(format!("could not start the source daemon: {e}"));
            }
            match wait_for_socket(&r, start_timeout) {
                Ok(s) => s,
                Err(e) => return fail(e),
            }
        }
    };
    copy(stream)
}

fn start_daemon(args: &DaemonArgs, r: &Resolved) -> io::Result<()> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&r.state_dir)?;
    let log = OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(r.state_dir.join("source.log"))?;
    let exe = std::env::current_exe()?;
    let mut cmd = Command::new(exe);
    cmd.args(args.daemon_argv(r))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::from(log));
    spawn_detached(cmd)
}

/// Runs `cmd` detached from this process: double fork + `setsid`; returns
/// once the intermediate child exited.
pub(crate) fn spawn_detached(mut cmd: Command) -> io::Result<()> {
    // SAFETY: only async-signal-safe calls (fork, _exit, setsid) between
    // fork and exec. The intermediate child exits at once, so the daemon is
    // re-parented and never becomes our zombie; setsid detaches it from the
    // SSH session's process group and terminal.
    unsafe {
        cmd.pre_exec(|| {
            match libc::fork() {
                -1 => return Err(io::Error::last_os_error()),
                0 => {}
                _ => libc::_exit(0),
            }
            if libc::setsid() == -1 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = cmd.spawn()?;
    child.wait()?;
    Ok(())
}

fn wait_for_socket(r: &Resolved, timeout: Duration) -> Result<UnixStream, String> {
    let deadline = Instant::now() + timeout;
    let mut delay = Duration::from_millis(5);
    loop {
        match UnixStream::connect(&r.socket) {
            Ok(s) => return Ok(s),
            Err(e) if Instant::now() >= deadline => {
                return Err(format!(
                    "the source daemon did not open {} within {:?} ({e}); see {}",
                    r.socket.display(),
                    timeout,
                    r.state_dir.join("source.log").display()
                ))
            }
            Err(_) => {
                std::thread::sleep(delay);
                delay = (delay * 2).min(Duration::from_millis(100));
            }
        }
    }
}

fn copy(stream: UnixStream) -> ExitCode {
    let to_daemon = match stream.try_clone() {
        Ok(s) => s,
        Err(e) => return fail(e),
    };
    std::thread::spawn(move || {
        let mut to_daemon = to_daemon;
        let mut stdin = io::stdin().lock();
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            match stdin.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if to_daemon.write_all(&buf[..n]).is_err() {
                        // The daemon side is gone: nothing more to do.
                        std::process::exit(0);
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }
        // stdin closed: let the daemon finish and close its side.
        let _ = to_daemon.shutdown(Shutdown::Write);
    });
    // Unbuffered stdout (fd 1); not closed on drop.
    // SAFETY: fd 1 is open for the life of the process.
    let mut stdout = ManuallyDrop::new(unsafe { std::fs::File::from_raw_fd(1) });
    let mut from_daemon = stream;
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        match from_daemon.read(&mut buf) {
            Ok(0) => return ExitCode::SUCCESS,
            Ok(n) => {
                if stdout.write_all(&buf[..n]).is_err() {
                    return ExitCode::SUCCESS;
                }
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return ExitCode::SUCCESS,
        }
    }
}
