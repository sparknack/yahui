//! Server-instance evidence and the runtime epoch.
//!
//! The epoch must change if and only if the Herdr server process was
//! restarted. Two kinds of evidence identify one server process:
//!
//! 1. **Process identity of the JSON API socket's peer** (always available
//!    while the API answers, also on an empty server). The liveness probe
//!    connects to `herdr.sock`, reads the peer's PID ([`peer_pid`]) and
//!    answers a `ping` on that same connection. The PID is combined with the
//!    process start time and an ID of the current boot, which together name
//!    one process for the lifetime of the machine (PID reuse gives a
//!    different start time):
//!    - Linux: PID from `SO_PEERCRED` (tokio `peer_cred`), start time from
//!      `/proc/<pid>/stat` field 22, boot ID from
//!      `/proc/sys/kernel/random/boot_id`;
//!    - macOS: PID from the `LOCAL_PEERPID` socket option, start time
//!      (seconds and microseconds) from `proc_pidinfo(PROC_PIDTBSDINFO)`,
//!      boot ID from the `kern.bootsessionuuid` sysctl (a UUID made at each
//!      boot; unlike `kern.boottime` it does not move when the clock is set).
//!
//!    Where this cannot be read (another OS, or Herdr in another PID
//!    namespace so the PID reads as 0), the API socket file's identity is
//!    used instead (device, inode, change time): a new server must unlink
//!    and bind a new socket file.
//! 2. **The ClientShell `boot_id`** (`"<pid>-<unix nanos>"`, upstream
//!    `server/headless.rs` `client_shell_boot_id`), the official boot
//!    evidence (architecture §3.1). It is only read through an inactive
//!    ClientShell connection, and only once the server has a workspace,
//!    because Herdr creates a default workspace for any ClientShell
//!    connection to an empty server (§11.2).
//!
//! The epoch is a hash of (1), so it is the same for every source process
//! that observes the same Herdr process, and it exists on an empty server.
//! (2) confirms it: when the boot ID is read, its PID must equal the peer
//! PID (when known); and a boot ID that differs from the one confirmed for
//! the same instance means a different server, so the epoch is re-derived
//! from (1)+(2). In practice (2) never changes the epoch; it guards (1).

use std::path::Path;

use sha2::{Digest, Sha256};

/// Process-identity evidence of the server answering a socket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instance {
    /// The opaque key the epoch is derived from.
    pub key: String,
    /// The server PID when it is meaningful in our PID namespace.
    pub pid: Option<u32>,
}

/// The epoch for an instance key (and the confirmed boot ID if the key had
/// to be extended).
pub fn epoch_of(key: &str) -> String {
    let digest = Sha256::digest(key.as_bytes());
    let hex: String = digest.iter().take(10).map(|b| format!("{b:02x}")).collect();
    format!("h{hex}")
}

/// Field 22 (`starttime`) of `/proc/<pid>/stat`.
pub fn proc_start_time(stat: &str) -> Option<u64> {
    // The command name (field 2) is parenthesised and may contain spaces.
    let rest = stat.rsplit_once(')')?.1;
    rest.split_whitespace().nth(19)?.parse().ok()
}

#[cfg(target_os = "linux")]
fn linux_identity(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").ok()?;
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let start = proc_start_time(&stat)?;
    Some(format!("proc:{}:{pid}:{start}", boot.trim()))
}

fn socket_identity(socket: &Path, pid: Option<u32>) -> Option<String> {
    use std::os::unix::fs::MetadataExt;
    let m = std::fs::metadata(socket).ok()?;
    Some(format!(
        "sock:{}:{}:{}:{}.{}",
        pid.unwrap_or(0),
        m.dev(),
        m.ino(),
        m.ctime(),
        m.ctime_nsec()
    ))
}

/// The macOS process key: boot session, PID and start time (microseconds).
pub fn darwin_key(boot: &str, pid: u32, start_sec: u64, start_usec: u64) -> String {
    format!("darwin:{boot}:{pid}:{start_sec}.{start_usec:06}")
}

#[cfg(target_os = "macos")]
mod darwin {
    use std::ffi::CStr;
    use std::os::fd::AsRawFd;

    /// `kern.bootsessionuuid`: a UUID made at each boot.
    pub fn boot_session() -> Option<String> {
        let mut buf = [0u8; 64];
        let mut len = buf.len();
        // SAFETY: buf/len describe a writable buffer; the name is NUL-terminated.
        let r = unsafe {
            libc::sysctlbyname(
                c"kern.bootsessionuuid".as_ptr(),
                buf.as_mut_ptr().cast(),
                &mut len,
                std::ptr::null_mut(),
                0,
            )
        };
        if r != 0 {
            return None;
        }
        let s = CStr::from_bytes_until_nul(&buf).ok()?.to_str().ok()?;
        (!s.is_empty()).then(|| s.to_owned())
    }

    /// Start time of `pid` (seconds, microseconds since the epoch).
    pub fn start_time(pid: u32) -> Option<(u64, u64)> {
        let mut info = std::mem::MaybeUninit::<libc::proc_bsdinfo>::zeroed();
        let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
        // SAFETY: the buffer is `size` bytes of a proc_bsdinfo.
        let n = unsafe {
            libc::proc_pidinfo(
                pid as libc::c_int,
                libc::PROC_PIDTBSDINFO,
                0,
                info.as_mut_ptr().cast(),
                size,
            )
        };
        if n != size {
            return None;
        }
        // SAFETY: proc_pidinfo filled all of it.
        let info = unsafe { info.assume_init() };
        (info.pbi_pid == pid).then_some((info.pbi_start_tvsec, info.pbi_start_tvusec))
    }

    pub fn identity(pid: u32) -> Option<String> {
        if pid == 0 {
            return None;
        }
        let (sec, usec) = start_time(pid)?;
        Some(super::darwin_key(&boot_session()?, pid, sec, usec))
    }

    /// The PID of the process at the other end of a connected Unix socket
    /// (`LOCAL_PEERPID`: the process that created the peer socket; tokio's
    /// `peer_cred` reads `LOCAL_PEEREPID`, the effective one, instead).
    pub fn peer_pid(sock: &impl AsRawFd) -> Option<u32> {
        let mut pid: libc::pid_t = 0;
        let mut len = std::mem::size_of::<libc::pid_t>() as libc::socklen_t;
        // SAFETY: pid/len describe a writable pid_t.
        let r = unsafe {
            libc::getsockopt(
                sock.as_raw_fd(),
                libc::SOL_LOCAL,
                libc::LOCAL_PEERPID,
                (&mut pid as *mut libc::pid_t).cast(),
                &mut len,
            )
        };
        (r == 0 && pid > 0).then_some(pid as u32)
    }
}

fn process_identity(pid: u32) -> Option<String> {
    #[cfg(target_os = "linux")]
    return linux_identity(pid);
    #[cfg(target_os = "macos")]
    return darwin::identity(pid);
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = pid;
        None
    }
}

/// The PID of the server answering on a connected API socket.
pub fn peer_pid(stream: &tokio::net::UnixStream) -> Option<u32> {
    #[cfg(target_os = "macos")]
    return darwin::peer_pid(stream);
    #[cfg(not(target_os = "macos"))]
    stream
        .peer_cred()
        .ok()
        .and_then(|c| c.pid())
        .and_then(|p| u32::try_from(p).ok())
}

/// The instance evidence for a server whose API socket peer has `pid`.
pub fn identify(socket: &Path, pid: Option<u32>) -> Option<Instance> {
    if let Some(key) = pid.and_then(process_identity) {
        return Some(Instance { key, pid });
    }
    socket_identity(socket, pid).map(|key| Instance { key, pid: None })
}

/// The PID part of a ClientShell boot ID (`"<pid>-<nanos>"`).
pub fn boot_pid(boot_id: &str) -> Option<u32> {
    boot_id.split_once('-')?.0.parse().ok()
}

/// Checks a boot ID against the instance evidence: `true` when it is
/// consistent (or cannot be compared).
pub fn boot_matches(instance: &Instance, boot_id: &str) -> bool {
    match (instance.pid, boot_pid(boot_id)) {
        (Some(a), Some(b)) => a == b,
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_time_is_field_22_even_with_spaces_in_comm() {
        let stat =
            "123 (herdr server) S 1 123 123 0 -1 4194560 100 0 0 0 1 2 0 0 20 0 3 0 987654 1000 10";
        assert_eq!(proc_start_time(stat), Some(987654));
        assert_eq!(proc_start_time("garbage"), None);
    }

    #[test]
    fn boot_id_pid_and_match() {
        assert_eq!(boot_pid("4242-1700000000000000000"), Some(4242));
        assert_eq!(boot_pid("nonsense"), None);
        let i = Instance {
            key: "k".into(),
            pid: Some(4242),
        };
        assert!(boot_matches(&i, "4242-1"));
        assert!(!boot_matches(&i, "4243-1"));
        let unknown = Instance {
            key: "k".into(),
            pid: None,
        };
        assert!(boot_matches(&unknown, "1-1"));
    }

    #[test]
    fn epoch_is_deterministic_and_opaque() {
        assert_eq!(epoch_of("proc:a:1:2"), epoch_of("proc:a:1:2"));
        assert_ne!(epoch_of("proc:a:1:2"), epoch_of("proc:a:1:3"));
        assert!(!epoch_of("proc:a:1:2").contains("proc"));
    }

    #[test]
    fn identity_of_our_own_process() {
        let me = std::process::id();
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("s");
        let _l = std::os::unix::net::UnixListener::bind(&sock).unwrap();
        let a = identify(&sock, Some(me)).unwrap();
        let b = identify(&sock, Some(me)).unwrap();
        assert_eq!(a, b);
        if cfg!(target_os = "linux") {
            assert!(a.key.starts_with("proc:"), "{}", a.key);
            assert_eq!(a.pid, Some(me));
        }
        if cfg!(target_os = "macos") {
            assert!(a.key.starts_with("darwin:"), "{}", a.key);
            assert!(a.key.contains(&format!(":{me}:")), "{}", a.key);
            assert_eq!(a.pid, Some(me));
        }
        // An invisible PID falls back to the socket file's identity.
        let c = identify(&sock, Some(0)).unwrap();
        assert!(c.key.starts_with("sock:"));
        assert_eq!(c.pid, None);
    }

    #[test]
    fn darwin_key_names_boot_pid_and_start() {
        assert_eq!(
            darwin_key("B-1", 42, 1700000000, 5),
            "darwin:B-1:42:1700000000.000005"
        );
        assert_ne!(darwin_key("B", 42, 1, 0), darwin_key("B", 42, 1, 1));
        assert_ne!(darwin_key("B", 42, 1, 0), darwin_key("C", 42, 1, 0));
    }

    /// The identity names the process, not the socket file: touching the
    /// socket file (its change time moves) keeps it; where the OS gives
    /// process evidence (Linux, macOS) another process has another one.
    #[test]
    fn identity_follows_the_process_not_the_socket_file() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("s");
        let _l = std::os::unix::net::UnixListener::bind(&sock).unwrap();
        let spawn = || std::process::Command::new("sleep").arg("30").spawn().unwrap();
        let mut a = spawn();
        let ka = identify(&sock, Some(a.id())).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::set_permissions(&sock, std::fs::Permissions::from_mode(0o600)).unwrap();
        let ka2 = identify(&sock, Some(a.id())).unwrap();
        let mut b = spawn();
        let kb = identify(&sock, Some(b.id())).unwrap();
        for c in [&mut a, &mut b] {
            let _ = c.kill();
            let _ = c.wait();
        }
        if cfg!(any(target_os = "linux", target_os = "macos")) {
            assert_eq!(ka, ka2, "a chmod of the socket file must not change the instance");
            assert_ne!(ka.key, kb.key);
            assert_eq!(ka.pid, Some(a.id()));
        }
    }

    /// The probe's PID is the process at the other end of the socket.
    #[tokio::test]
    async fn peer_pid_is_the_listening_process() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("s");
        let l = tokio::net::UnixListener::bind(&sock).unwrap();
        let c = tokio::net::UnixStream::connect(&sock).await.unwrap();
        let _accepted = l.accept().await.unwrap();
        assert_eq!(peer_pid(&c), Some(std::process::id()));
    }
}
