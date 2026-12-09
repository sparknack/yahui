//! `yahui-gateway stop --state-dir DIR`: stops the source daemon of one
//! state directory, and nothing else.
//!
//! The daemon holds an exclusive `flock` on `<state-dir>/lock` for its whole
//! life and writes its pid into that file after taking the lock
//! (yahui-source `store::LockFile`). So: if the lock can be taken, no daemon
//! runs; otherwise the pid in the file is the holder's, and only that pid
//! is signalled (SIGTERM, then SIGKILL after the timeout). Herdr, agents and
//! every other process are never touched.

use std::fs::OpenOptions;
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::io::AsRawFd;
use std::path::Path;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stopped {
    /// No daemon held the lock.
    NotRunning,
    /// The daemon exited after SIGTERM.
    Stopped { pid: i32 },
    /// It did not exit in time and was killed.
    Killed { pid: i32 },
}

/// Whether the lock is held by someone (a daemon runs), and its pid.
pub fn holder(lock: &Path) -> Result<Option<i32>, String> {
    let mut f = match OpenOptions::new().read(true).open(lock) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{}: {e}", lock.display())),
    };
    // SAFETY: valid fd owned by `f`.
    let rc = unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if rc == 0 {
        // Free: nobody runs. Closing `f` releases it again.
        return Ok(None);
    }
    let e = std::io::Error::last_os_error();
    if e.raw_os_error() != Some(libc::EWOULDBLOCK) {
        return Err(format!("{}: {e}", lock.display()));
    }
    // The daemon writes its pid right after it takes the lock: an empty
    // file is a daemon starting (seen under load), not an error yet.
    let deadline = Instant::now() + PID_WAIT;
    loop {
        let mut text = String::new();
        f.seek(SeekFrom::Start(0))
            .and_then(|_| f.read_to_string(&mut text))
            .map_err(|e| format!("{}: {e}", lock.display()))?;
        match text.trim().parse::<i32>() {
            Ok(pid) if pid > 1 => return Ok(Some(pid)),
            _ if text.trim().is_empty() && Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            _ => {
                return Err(format!(
                    "{} is locked but names no process ({:?})",
                    lock.display(),
                    text.trim()
                ))
            }
        }
    }
}

/// How long a locked lock file may stay without a pid (its daemon starting).
const PID_WAIT: Duration = Duration::from_secs(2);

/// Stops the daemon of `state_dir`, waiting at most `timeout` for it to exit.
pub fn stop(state_dir: &Path, timeout: Duration) -> Result<Stopped, String> {
    let lock = state_dir.join("lock");
    let Some(pid) = holder(&lock)? else {
        return Ok(Stopped::NotRunning);
    };
    // SAFETY: a signal to the process that holds this state's lock.
    unsafe { libc::kill(pid, libc::SIGTERM) };
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if holder(&lock)?.is_none() {
            return Ok(Stopped::Stopped { pid });
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    if let Some(p) = holder(&lock)? {
        if p == pid {
            // SAFETY: as above.
            unsafe { libc::kill(pid, libc::SIGKILL) };
        }
    }
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if holder(&lock)?.is_none() {
            return Ok(Stopped::Killed { pid });
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Err(format!("the source daemon {pid} did not exit"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_free_or_missing_lock_means_nothing_runs() {
        let t = tempfile::tempdir().unwrap();
        assert_eq!(
            stop(t.path(), Duration::from_millis(10)),
            Ok(Stopped::NotRunning)
        );
        std::fs::write(t.path().join("lock"), "12345\n").unwrap();
        assert_eq!(
            stop(t.path(), Duration::from_millis(10)),
            Ok(Stopped::NotRunning),
            "a pid in a lock nobody holds is never signalled"
        );
    }

    #[test]
    fn a_daemon_that_has_not_written_its_pid_yet_is_waited_for() {
        use std::io::Write;
        let t = tempfile::tempdir().unwrap();
        let lock = t.path().join("lock");
        // Locked the daemon's way, the pid not written yet (the window
        // between `flock` and the write in `LockFile::acquire`).
        let mut f = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&lock)
            .unwrap();
        // SAFETY: valid fd owned by `f`.
        assert_eq!(
            unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) },
            0
        );
        let writer = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            writeln!(f, "4242").unwrap();
            f
        });
        assert_eq!(holder(&lock), Ok(Some(4242)));
        drop(writer.join().unwrap());
        assert_eq!(holder(&lock), Ok(None));
    }

    #[test]
    fn the_lock_holder_is_stopped() {
        let _spawns = crate::SPAWN_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let t = tempfile::tempdir().unwrap();
        let lock = t.path().join("lock");
        // A child that takes the lock the daemon's way and writes its pid.
        let script = format!(
            "import fcntl,os,time\nf=open({:?},'a+')\nfcntl.flock(f,fcntl.LOCK_EX)\nf.truncate(0)\nf.write(str(os.getpid())+'\\n')\nf.flush()\ntime.sleep(60)\n",
            lock.display().to_string()
        );
        let mut child = std::process::Command::new("python3")
            .args(["-I", "-c", &script])
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(30);
        while holder(&lock).unwrap().is_none() {
            assert!(Instant::now() < deadline, "the child never took the lock");
            std::thread::sleep(Duration::from_millis(20));
        }
        let r = stop(t.path(), Duration::from_secs(5)).unwrap();
        assert_eq!(
            r,
            Stopped::Stopped {
                pid: child.id() as i32
            }
        );
        let _ = child.wait();
    }
}
