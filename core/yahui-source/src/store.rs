//! The source's private state store (architecture §2 "state store").
//!
//! Layout of `--state-dir` (directory 0700, files 0600):
//!
//! ```text
//! lock          flock(2) held for the daemon's lifetime; contains its pid
//! id_key        32 random bytes: the ID-derivation key (written first)
//! machine_id    the machine's global identity (written second)
//! journal/      one file per command (see `journal`)
//! groups.json   the Workspace Groups store (see `groups`), written on its first change
//! mutes.json    the tab and terminal mutes (see `mutes`), written on the first mute
//! seen.json     the seen marks (see `seen`), written on the first mark
//! shown.json    when each workspace was last shown (see `shown`), written on the first time
//! hues.json     each workspace's hue (see `hues`), written when the first is chosen
//! unheld-bindings.json     bindings to sessions their process does not hold (see `agent`)
//! dismissed-requests.json  lapsed requests the user dismissed (see `agent`)
//! source.log    stderr of a daemon started detached by `bridge`
//! ```
//!
//! Identity files are written once, atomically (temp file, fsync, rename,
//! fsync directory) and never regenerated: a missing `id_key` next to an
//! existing `machine_id` is an error, because regenerating it would silently
//! change every derived ID. The cache directory is separate and holds nothing
//! that identity or IDs depend on.

use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use yahui_protocol::MachineId;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("another source daemon holds {0}")]
    Locked(PathBuf),
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("{0}")]
    Invalid(String),
}

fn io_err(path: &Path) -> impl FnOnce(io::Error) -> StoreError + '_ {
    move |source| StoreError::Io {
        path: path.to_owned(),
        source,
    }
}

/// Creates `dir` (and missing parents) with mode 0700 and makes sure it is
/// private: owned by this user, no group/other bits. A directory we own with
/// looser bits is tightened; one owned by someone else is an error.
pub fn ensure_private_dir(dir: &Path) -> Result<(), StoreError> {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .map_err(io_err(dir))?;
    let md = fs::metadata(dir).map_err(io_err(dir))?;
    // SAFETY: geteuid has no preconditions.
    let euid = unsafe { libc::geteuid() };
    if md.uid() != euid {
        return Err(StoreError::Invalid(format!(
            "{} is owned by uid {}, not by this user",
            dir.display(),
            md.uid()
        )));
    }
    if md.mode() & 0o077 != 0 {
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).map_err(io_err(dir))?;
    }
    Ok(())
}

/// Checks that an existing directory is private without changing it.
pub fn check_private_dir(dir: &Path) -> Result<(), StoreError> {
    let md = fs::metadata(dir).map_err(io_err(dir))?;
    // SAFETY: geteuid has no preconditions.
    let euid = unsafe { libc::geteuid() };
    if md.uid() != euid || md.mode() & 0o077 != 0 {
        return Err(StoreError::Invalid(format!(
            "{} must be a directory owned by this user with mode 0700",
            dir.display()
        )));
    }
    Ok(())
}

fn fsync_dir(dir: &Path) -> io::Result<()> {
    File::open(dir)?.sync_all()
}

/// Writes `bytes` to `path` atomically and durably with mode 0600: a crash
/// leaves either the old content or the new one, never a torn file.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), StoreError> {
    let dir = path
        .parent()
        .ok_or_else(|| StoreError::Invalid(format!("{} has no parent", path.display())))?;
    let name = path
        .file_name()
        .ok_or_else(|| StoreError::Invalid(format!("{} has no file name", path.display())))?;
    let tmp = dir.join(format!(
        ".{}.tmp{}",
        name.to_string_lossy(),
        std::process::id()
    ));
    let res = (|| -> io::Result<()> {
        let mut f = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        fs::rename(&tmp, path)?;
        fsync_dir(dir)
    })();
    if res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    res.map_err(io_err(path))
}

/// Fills a buffer with OS randomness.
pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).expect("OS random source");
    b
}

/// Lowercase RFC 4648 base32 without padding.
pub fn base32(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";
    let mut out = String::with_capacity(bytes.len().div_ceil(5) * 8);
    let mut acc: u32 = 0;
    let mut bits = 0;
    for &b in bytes {
        acc = (acc << 8) | u32::from(b);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(ALPHABET[((acc >> bits) & 31) as usize] as char);
        }
    }
    if bits > 0 {
        out.push(ALPHABET[((acc << (5 - bits)) & 31) as usize] as char);
    }
    out
}

/// A random opaque token with a prefix, e.g. `c_…` for a cache epoch.
pub fn random_token(prefix: &str) -> String {
    format!("{prefix}_{}", base32(&random_bytes::<10>()))
}

/// An exclusive, non-blocking `flock` on a file (0600) that records our pid.
/// Released when dropped or when the process dies (including `kill -9`).
#[derive(Debug)]
pub struct LockFile {
    file: File,
    path: PathBuf,
}

impl LockFile {
    pub fn acquire(path: &Path) -> Result<LockFile, StoreError> {
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(path)
            .map_err(io_err(path))?;
        // SAFETY: valid fd owned by `file`.
        let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
        if rc != 0 {
            let e = io::Error::last_os_error();
            return if e.raw_os_error() == Some(libc::EWOULDBLOCK) {
                Err(StoreError::Locked(path.to_owned()))
            } else {
                Err(StoreError::Io {
                    path: path.to_owned(),
                    source: e,
                })
            };
        }
        file.set_len(0).map_err(io_err(path))?;
        writeln!(file, "{}", std::process::id()).map_err(io_err(path))?;
        Ok(LockFile {
            file,
            path: path.to_owned(),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for LockFile {
    fn drop(&mut self) {
        // SAFETY: valid fd owned by `self.file`.
        unsafe { libc::flock(self.file.as_raw_fd(), libc::LOCK_UN) };
    }
}

/// The opened state store. Holding it holds the state-dir lock.
#[derive(Debug)]
pub struct StateStore {
    dir: PathBuf,
    machine_id: MachineId,
    key: [u8; 32],
    _lock: LockFile,
}

const KEY_FILE: &str = "id_key";
const MACHINE_FILE: &str = "machine_id";

impl StateStore {
    /// Opens (creating on first use) the state store in `dir`. Fails with
    /// [`StoreError::Locked`] when another daemon uses it.
    pub fn open(dir: &Path) -> Result<StateStore, StoreError> {
        ensure_private_dir(dir)?;
        let lock = LockFile::acquire(&dir.join("lock"))?;
        let key_path = dir.join(KEY_FILE);
        let machine_path = dir.join(MACHINE_FILE);
        let key = match read_optional(&key_path)? {
            Some(bytes) => <[u8; 32]>::try_from(bytes.as_slice()).map_err(|_| {
                StoreError::Invalid(format!("{} is not 32 bytes", key_path.display()))
            })?,
            None => {
                if machine_path.exists() {
                    return Err(StoreError::Invalid(format!(
                        "{} exists but {} is missing; refusing to create a new key \
                         because that would change every derived ID",
                        machine_path.display(),
                        key_path.display()
                    )));
                }
                let key = random_bytes::<32>();
                write_atomic(&key_path, &key)?;
                key
            }
        };
        let machine_id = match read_optional(&machine_path)? {
            Some(bytes) => {
                let s = String::from_utf8(bytes).map_err(|_| {
                    StoreError::Invalid(format!("{} is not UTF-8", machine_path.display()))
                })?;
                let s = s.trim();
                if s.is_empty() || !s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
                    return Err(StoreError::Invalid(format!(
                        "{} does not hold a machine id",
                        machine_path.display()
                    )));
                }
                MachineId::from(s)
            }
            None => {
                let id = format!("m_{}", base32(&random_bytes::<16>()));
                write_atomic(&machine_path, id.as_bytes())?;
                MachineId::from(id)
            }
        };
        let journal = dir.join("journal");
        ensure_private_dir(&journal)?;
        Ok(StateStore {
            dir: dir.to_owned(),
            machine_id,
            key,
            _lock: lock,
        })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }
    pub fn machine_id(&self) -> &MachineId {
        &self.machine_id
    }
    /// The ID-derivation key. Never logged or sent anywhere.
    pub fn id_key(&self) -> &[u8; 32] {
        &self.key
    }
    pub fn journal_dir(&self) -> PathBuf {
        self.dir.join("journal")
    }
    /// The Workspace Groups store file ([`crate::groups`]).
    pub fn groups_file(&self) -> PathBuf {
        self.dir.join(crate::groups::FILE_NAME)
    }
    /// The tab and terminal mutes file ([`crate::mutes`]).
    pub fn mutes_file(&self) -> PathBuf {
        self.dir.join(crate::mutes::FILE_NAME)
    }

    /// The seen marks file ([`crate::seen`]).
    pub fn seen_file(&self) -> PathBuf {
        self.dir.join(crate::seen::FILE_NAME)
    }
    /// The shown times file ([`crate::shown`]).
    pub fn shown_file(&self) -> PathBuf {
        self.dir.join(crate::shown::FILE_NAME)
    }
    /// The workspace hues file ([`crate::hues`]).
    pub fn hues_file(&self) -> PathBuf {
        self.dir.join(crate::hues::FILE_NAME)
    }
    /// The unheld bindings kept over a restart ([`crate::agent::UNHELD_FILE`]).
    pub fn unheld_file(&self) -> PathBuf {
        self.dir.join(crate::agent::UNHELD_FILE)
    }
    /// The dismissed lapsed requests kept over a restart ([`crate::agent::DISMISSED_FILE`]).
    pub fn dismissed_file(&self) -> PathBuf {
        self.dir.join(crate::agent::DISMISSED_FILE)
    }
    /// The account usage settings file ([`crate::account_usage`]).
    pub fn account_usage_file(&self) -> PathBuf {
        self.dir.join(crate::account_usage::FILE_NAME)
    }
    /// Where downloaded tools live (tokscale, [`crate::tokscale`]).
    pub fn tools_dir(&self) -> PathBuf {
        self.dir.join(crate::account_usage::TOOLS_DIR)
    }
}

fn read_optional(path: &Path) -> Result<Option<Vec<u8>>, StoreError> {
    match File::open(path) {
        Ok(mut f) => {
            let mut v = Vec::new();
            f.read_to_end(&mut v).map_err(io_err(path))?;
            Ok(Some(v))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(StoreError::Io {
            path: path.to_owned(),
            source: e,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mode(p: &Path) -> u32 {
        fs::metadata(p).unwrap().mode() & 0o777
    }

    #[test]
    fn base32_vectors() {
        // RFC 4648 test vectors, lowercase, no padding.
        assert_eq!(base32(b""), "");
        assert_eq!(base32(b"f"), "my");
        assert_eq!(base32(b"fo"), "mzxq");
        assert_eq!(base32(b"foo"), "mzxw6");
        assert_eq!(base32(b"foob"), "mzxw6yq");
        assert_eq!(base32(b"fooba"), "mzxw6ytb");
        assert_eq!(base32(b"foobar"), "mzxw6ytboi");
    }

    #[test]
    fn creates_private_store_and_keeps_identity() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("a/state");
        let (id, key) = {
            let s = StateStore::open(&dir).unwrap();
            assert_eq!(mode(&dir), 0o700);
            assert_eq!(mode(&dir.join("journal")), 0o700);
            for f in ["id_key", "machine_id", "lock"] {
                assert_eq!(mode(&dir.join(f)), 0o600, "{f}");
            }
            assert!(s.machine_id().as_str().starts_with("m_"));
            (s.machine_id().clone(), *s.id_key())
        };
        let s = StateStore::open(&dir).unwrap();
        assert_eq!(s.machine_id(), &id);
        assert_eq!(s.id_key(), &key);
    }

    #[test]
    fn second_open_is_locked() {
        let tmp = tempfile::tempdir().unwrap();
        let _a = StateStore::open(tmp.path()).unwrap();
        assert!(matches!(
            StateStore::open(tmp.path()),
            Err(StoreError::Locked(_))
        ));
    }

    #[test]
    fn missing_key_with_existing_identity_is_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        drop(StateStore::open(tmp.path()).unwrap());
        fs::remove_file(tmp.path().join("id_key")).unwrap();
        assert!(matches!(
            StateStore::open(tmp.path()),
            Err(StoreError::Invalid(_))
        ));
    }

    #[test]
    fn loose_dir_is_tightened() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("s");
        fs::create_dir(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        drop(StateStore::open(&dir).unwrap());
        assert_eq!(mode(&dir), 0o700);
    }

    #[test]
    fn write_atomic_replaces() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("f");
        write_atomic(&p, b"one").unwrap();
        write_atomic(&p, b"two").unwrap();
        assert_eq!(fs::read(&p).unwrap(), b"two");
        assert_eq!(mode(&p), 0o600);
        assert_eq!(
            fs::read_dir(tmp.path()).unwrap().count(),
            1,
            "no temp files left"
        );
    }
}
