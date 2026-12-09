//! The owner's local socket (v0.0.1: the Mac app carries its hub).
//!
//! A hub may listen on a Unix socket besides (or instead of) its TLS port.
//! The socket lives in a directory of the hub's own OS user with mode 0700,
//! the socket itself has mode 0600, and every connection's peer uid is
//! checked against the hub's effective uid. A connection that passes is the
//! **owner**: it gets control permission without a device key (the file
//! permissions are the proof), and only it may pair and revoke devices and
//! start or stop the hub's listener. Nothing else gets that trust: a TCP
//! connection always needs a paired device's key, and a process of
//! another OS user is refused before its hello is read.
//!
//! Several OS users on one computer each run their own hub on their own
//! socket under their own home: no fixed port, nothing to collide on and no
//! way into each other's hub.

use crate::store::Device;
use std::fmt;
use std::net::SocketAddr;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::Path;
use yahui_protocol::jsonrpc::Permission;

/// The device id a local owner connection is reported with.
pub const OWNER_DEVICE_ID: &str = "local-owner";

/// Who is on the other end of a client connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Peer {
    /// A TLS connection from the network: a paired device must
    /// authenticate. `local` is the hub address it dialled; `device_key` the
    /// DER public key of the certificate it presented (TLS proved it holds
    /// the private key).
    Tcp {
        peer: SocketAddr,
        local: SocketAddr,
        device_key: Vec<u8>,
        /// Arrived through the relay (step 3): `peer` and `local` mean nothing.
        relayed: bool,
        /// Arrived at the relay rendezvous of this pairing window (docs
        /// 02.08 "Pairing through the relay"): only a claim of that window
        /// is served on it, and it waits for the owner's approval.
        pairing: Option<String>,
    },
    /// A process of the hub's own OS user on the local socket.
    LocalOwner { uid: u32 },
}

impl Peer {
    pub fn is_local_owner(&self) -> bool {
        matches!(self, Peer::LocalOwner { .. })
    }
}

impl fmt::Display for Peer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Peer::Tcp { relayed: true, .. } => write!(f, "relay"),
            Peer::Tcp { peer, .. } => write!(f, "{peer}"),
            Peer::LocalOwner { uid } => write!(f, "local socket (uid {uid})"),
        }
    }
}

/// The device record a local owner connection runs as (never stored).
pub fn owner_device() -> Device {
    Device {
        id: OWNER_DEVICE_ID.into(),
        name: "owner (local socket)".into(),
        kind: "owner".into(),
        permission: Permission::Control,
        public_key: String::new(),
        key_sha256: String::new(),
        created_at_unix: 0,
        revoked_at_unix: None,
    }
}

fn euid() -> u32 {
    // SAFETY: geteuid has no preconditions.
    unsafe { libc::geteuid() }
}

/// The trust rule: only a peer with the hub's own uid is the owner.
pub fn trust(peer_uid: u32, own_uid: u32) -> Result<Peer, String> {
    if peer_uid == own_uid {
        Ok(Peer::LocalOwner { uid: peer_uid })
    } else {
        Err(format!(
            "peer uid {peer_uid} is not the hub's own user (uid {own_uid})"
        ))
    }
}

/// The peer of an accepted local connection, if it is the owner.
pub fn peer_of(stream: &tokio::net::UnixStream) -> Result<Peer, String> {
    let cred = stream
        .peer_cred()
        .map_err(|e| format!("cannot read the peer's credentials: {e}"))?;
    trust(cred.uid(), euid())
}

/// Longest socket path `bind` accepts (`sun_path` is 104 bytes on macOS,
/// 108 on Linux, both with the terminating NUL).
pub const MAX_SOCKET_PATH: usize = 103;

/// Checks that `dir` is private: owned by the hub's user, no access for
/// group or others.
pub fn check_private_dir(dir: &Path) -> Result<(), String> {
    let m = std::fs::metadata(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    if !m.is_dir() {
        return Err(format!("{} is not a directory", dir.display()));
    }
    if m.uid() != euid() {
        return Err(format!(
            "{} belongs to another user (uid {}); the hub's socket must be in a directory of its own user",
            dir.display(),
            m.uid()
        ));
    }
    if m.mode() & 0o077 != 0 {
        return Err(format!(
            "{} is open to other users (mode {:o}); it must be 0700",
            dir.display(),
            m.mode() & 0o777
        ));
    }
    Ok(())
}

/// Binds the owner's socket: creates its directory 0700 when missing,
/// refuses a directory others can enter, replaces a stale socket (none
/// answers on it), refuses one another hub serves, and makes the socket 0600.
pub fn bind(path: &Path) -> Result<tokio::net::UnixListener, String> {
    let len = path.as_os_str().len();
    if len > MAX_SOCKET_PATH {
        return Err(format!(
            "the socket path {} is {len} bytes long; at most {MAX_SOCKET_PATH} fit in a Unix socket address",
            path.display()
        ));
    }
    let dir = path
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .ok_or_else(|| format!("{}: no directory", path.display()))?;
    if !dir.exists() {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
            .map_err(|e| format!("{}: {e}", dir.display()))?;
        // The mode of a directory made here is ours to set, whatever the umask.
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    }
    check_private_dir(dir)?;
    if std::fs::symlink_metadata(path).is_ok() {
        if std::os::unix::net::UnixStream::connect(path).is_ok() {
            return Err(format!(
                "another hub already listens on {} (is Yahui already running?)",
                path.display()
            ));
        }
        std::fs::remove_file(path).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    let l = tokio::net::UnixListener::bind(path).map_err(|e| format!("{}: {e}", path.display()))?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
        .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(l)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_hubs_own_user_is_the_owner() {
        assert_eq!(trust(501, 501), Ok(Peer::LocalOwner { uid: 501 }));
        assert!(trust(502, 501).is_err());
        assert!(
            trust(0, 501).is_err(),
            "not even root is the owner of another user's hub"
        );
        let d = owner_device();
        assert_eq!(d.permission, Permission::Control);
        assert_eq!(d.id, OWNER_DEVICE_ID);
    }

    #[tokio::test]
    async fn bind_makes_a_private_directory_and_socket() {
        let t = tempfile::tempdir().unwrap();
        let sock = t.path().join("run/hub.sock");
        let l = bind(&sock).unwrap();
        let dm = std::fs::metadata(t.path().join("run")).unwrap();
        assert_eq!(dm.mode() & 0o777, 0o700);
        let sm = std::fs::symlink_metadata(&sock).unwrap();
        assert_eq!(sm.mode() & 0o777, 0o600);
        // A second hub on the same socket is refused while the first serves.
        let e = bind(&sock).unwrap_err();
        assert!(e.contains("already listens"), "{e}");
        drop(l);
        // A stale socket (nobody listens) is replaced.
        let _l2 = bind(&sock).unwrap();
    }

    #[test]
    fn a_directory_others_can_enter_is_refused() {
        let t = tempfile::tempdir().unwrap();
        let open = t.path().join("open");
        std::fs::create_dir(&open).unwrap();
        std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o755)).unwrap();
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let _g = rt.enter();
        let e = bind(&open.join("hub.sock")).unwrap_err();
        assert!(e.contains("0700"), "{e}");
    }

    #[test]
    fn a_too_long_path_is_refused_with_its_length() {
        let long = format!("/tmp/{}/hub.sock", "x".repeat(120));
        let e = bind(Path::new(&long)).unwrap_err();
        assert!(e.contains("bytes long"), "{e}");
    }
}
