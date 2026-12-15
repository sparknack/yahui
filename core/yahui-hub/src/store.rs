//! The hub's private state: identity, TLS certificate and the device
//! registry (02.01 "Its only persistent state is its own identity, device
//! authorizations and endpoint configuration"; 02.07).
//!
//! Layout of the state directory (0700; files 0600, written atomically):
//! - `identity.json`: `{gateway_id}`.
//! - `cert.pem`, `key.pem`: the self-signed certificate devices pin by
//!   SHA-256 (the "hub identity" of the pairing QR code).
//! - `devices.json`: the device registry: each paired device's public key,
//!   name and permission (never a secret); revoked devices stay as records.
//! - `device-activity.json`: when each device was last connected, and how
//!   (local to this hub, not part of the registry).
//! - `listen.json`: whether devices may connect over the network, and the port.
//! - `relay.json`: this hub's own relay; `relays/<manager>.json`: the relay
//!   of each hub that manages this machine (a machine hub listens on each).
//! - `replicas/<manager>.json`: the registry of each hub that manages this machine.
//! - `machines.json`: a cache of discovered machine identities (key → machine_id),
//!   so a machine the hub has seen stays listed while its link is down.
//!
//! An exclusive lock on the directory orders whatever reads a file to write
//! it: the first open (identity and certificate), a replica's apply, and
//! every change of `devices.json`, `device-activity.json`, `listen.json`,
//! `machines.json`, `relay.json` and `relays/<manager>.json`, which reads the
//! file, changes it and writes it back under the lock
//! (`HubStore::change_json`, `HubStore::change_relay`; the store has no
//! other way to write them). Of two changes at once, by two threads or two
//! processes, neither overwrites the other. A thread holds the lock once at
//! a time: asking for it again while holding it fails at once instead of
//! waiting for itself.

use base64::Engine;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::io::Write;
use std::marker::PhantomData;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use yahui_protocol::jsonrpc::Permission;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("{0}: {1}")]
    Io(PathBuf, std::io::Error),
    #[error("{0}: invalid content: {1}")]
    Invalid(PathBuf, String),
    #[error("no device {0}")]
    NoDevice(String),
    #[error("{0}")]
    Other(String),
}

fn io_err(p: &Path) -> impl FnOnce(std::io::Error) -> StoreError + '_ {
    move |e| StoreError::Io(p.to_owned(), e)
}

/// A managing hub's gateway id as a file name (`gw_<hex>`).
pub fn valid_manager(m: &str) -> bool {
    !m.is_empty()
        && m.len() <= 128
        && m.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Lowercase hex.
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// `n` random bytes from the OS.
pub fn random_bytes(n: usize) -> Vec<u8> {
    let mut v = vec![0u8; n];
    getrandom::fill(&mut v).expect("OS randomness");
    v
}

/// SHA-256 as lowercase hex.
pub fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

pub fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Writes `bytes` to `path` atomically with mode 0600 (temp file, fsync, rename).
pub fn write_private(path: &Path, bytes: &[u8]) -> Result<(), StoreError> {
    let dir = path.parent().expect("file in a directory");
    let tmp = dir.join(format!(
        ".{}.{}.tmp",
        path.file_name().unwrap().to_string_lossy(),
        hex(&random_bytes(6))
    ));
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)
        .map_err(io_err(&tmp))?;
    f.write_all(bytes).map_err(io_err(&tmp))?;
    f.sync_all().map_err(io_err(&tmp))?;
    drop(f);
    std::fs::rename(&tmp, path).map_err(io_err(path))?;
    if let Ok(d) = std::fs::File::open(dir) {
        let _ = d.sync_all();
    }
    Ok(())
}

thread_local! {
    /// Whether this thread holds a [`DirLock`].
    static HOLDS_LOCK: Cell<bool> = const { Cell::new(false) };
}

/// An exclusive `flock` on a store directory, released when dropped. Not
/// `Send`: it is released by the thread that took it.
struct DirLock {
    _file: std::fs::File,
    _thread: PhantomData<*const ()>,
}

impl Drop for DirLock {
    fn drop(&mut self) {
        HOLDS_LOCK.set(false);
    }
}

/// Locks `dir` exclusively. The lock belongs to the open descriptor, so it
/// excludes other threads of this process as well as other processes, and
/// a second descriptor of the thread that holds it would wait for itself
/// forever: a thread that holds one gets an error instead.
fn lock_dir(dir: &Path) -> Result<DirLock, StoreError> {
    if HOLDS_LOCK.get() {
        return Err(StoreError::Other(format!(
            "{}: this thread already holds the store's lock",
            dir.display()
        )));
    }
    let f = std::fs::File::open(dir).map_err(io_err(dir))?;
    loop {
        // SAFETY: a valid descriptor owned by `f`.
        if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX) } == 0 {
            HOLDS_LOCK.set(true);
            return Ok(DirLock {
                _file: f,
                _thread: PhantomData,
            });
        }
        let e = std::io::Error::last_os_error();
        if e.kind() != std::io::ErrorKind::Interrupted {
            return Err(StoreError::Io(dir.to_owned(), e));
        }
    }
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Result<Option<T>, StoreError> {
    match std::fs::read(path) {
        Ok(b) => serde_json::from_slice(&b)
            .map(Some)
            .map_err(|e| StoreError::Invalid(path.to_owned(), e.to_string())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(StoreError::Io(path.to_owned(), e)),
    }
}

/// A missing file is the default; one that cannot be read is an error (the
/// registry is never replaced by an empty one).
fn read_or_default<T: DeserializeOwned + Default>(path: &Path) -> Result<T, StoreError> {
    Ok(read_json(path)?.unwrap_or_default())
}

/// A missing file, or one that cannot be read, is the default: local facts
/// and settings, where the next change replaces a damaged file.
fn read_or_reset<T: DeserializeOwned + Default>(path: &Path) -> T {
    read_json(path).ok().flatten().unwrap_or_default()
}

fn write_json<T: Serialize>(path: &Path, v: &T) -> Result<(), StoreError> {
    write_private(path, &serde_json::to_vec_pretty(v).expect("serializes"))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Identity {
    gateway_id: String,
}

/// One paired device: its public key and what it may do. This record is
/// all that is ever stored about a device: no secret, so the registry can
/// be copied to other machines (step 2: each machine's gateway accepts the
/// owner's devices itself; docs/02-gateway/02.07 "Registry").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Device {
    pub id: String,
    pub name: String,
    /// `iPhone`, `iPad`, `cli`… as the device said when it paired.
    #[serde(default)]
    pub kind: String,
    pub permission: Permission,
    /// The device's public key: DER SubjectPublicKeyInfo, standard base64.
    pub public_key: String,
    /// SHA-256 (hex) of that DER: how a TLS peer is matched to its record.
    pub key_sha256: String,
    pub created_at_unix: u64,
    /// Set when revoked; the record stays so a revocation can be replicated
    /// and the id is never reused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revoked_at_unix: Option<u64>,
}

impl Device {
    pub fn is_revoked(&self) -> bool {
        self.revoked_at_unix.is_some()
    }
}

/// Why a TLS peer's key is not accepted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyRefusal {
    /// No record has this key.
    Unknown,
    /// Every record with this key is revoked.
    Revoked,
}

/// `devices.json`: the registry. `revision` grows with every change (step 2
/// replicates the registry by revision).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DeviceFile {
    #[serde(default)]
    pub revision: u64,
    #[serde(default)]
    pub devices: Vec<Device>,
}

impl DeviceFile {
    /// The active device with this key (SHA-256 of its SPKI DER, hex).
    pub fn authenticate_key(&self, key_sha256: &str) -> Result<&Device, KeyRefusal> {
        let want = key_sha256.to_ascii_lowercase();
        let mut seen = false;
        for d in self
            .devices
            .iter()
            .filter(|d| ct_eq(d.key_sha256.as_bytes(), want.as_bytes()))
        {
            if !d.is_revoked() {
                return Ok(d);
            }
            seen = true;
        }
        Err(if seen {
            KeyRefusal::Revoked
        } else {
            KeyRefusal::Unknown
        })
    }

    /// Whether `device_id` is currently authorized (exists, not revoked).
    pub fn is_active(&self, device_id: &str) -> bool {
        self.devices
            .iter()
            .any(|d| d.id == device_id && !d.is_revoked())
    }

    pub fn get(&self, device_id: &str) -> Option<&Device> {
        self.devices.iter().find(|d| d.id == device_id)
    }
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// When a device was last connected and through which hub address.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceActivity {
    pub last_seen_unix: u64,
    /// The hub address the device dialled (`192.0.2.4:7443`).
    #[serde(default)]
    pub via: String,
}

/// Network listening, as the owner set it (`hub.set_listening`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListenSettings {
    /// "Allow devices to connect"; off until the owner turns it on.
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_port")]
    pub port: u16,
}

/// The relay this hub listens on (step 3, docs/02-gateway/02.08): set by
/// the owner on the Mac (`hub.set_relay`), by the Mac on each machine
/// (`machine-hub sync`). The credential grants relay use only.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelaySettings {
    pub url: String,
    pub token: String,
    /// This hub's id on the relay (128 random bits, hex; never a name).
    pub relay_id: String,
    /// "Reachable through relay".
    #[serde(default = "yes")]
    pub enabled: bool,
}

fn yes() -> bool {
    true
}

impl std::fmt::Debug for RelaySettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RelaySettings")
            .field("url", &self.url)
            .field("relay_id", &self.relay_id)
            .field("enabled", &self.enabled)
            .finish()
    }
}

/// The hub's TCP port when the owner allows devices (on each private address).
pub const DEFAULT_PORT: u16 = 7443;

fn default_port() -> u16 {
    DEFAULT_PORT
}

impl Default for ListenSettings {
    fn default() -> Self {
        ListenSettings {
            enabled: false,
            port: DEFAULT_PORT,
        }
    }
}

const DEVICES: &str = "devices.json";
const ACTIVITY: &str = "device-activity.json";
const LISTEN: &str = "listen.json";
const MACHINES: &str = "machines.json";
const RELAY: &str = "relay.json";

/// The opened state directory.
#[derive(Debug, Clone)]
pub struct HubStore {
    dir: PathBuf,
    gateway_id: String,
    cert_der: Vec<u8>,
}

impl HubStore {
    /// Opens the state directory, creating identity and certificate on first use.
    ///
    /// Every open reads or creates them under an exclusive lock on the
    /// directory, so concurrent opens (a hub starting while a command opens
    /// the same directory) all get the identity and pair the first one made.
    pub fn open(dir: &Path) -> Result<HubStore, StoreError> {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
            .map_err(io_err(dir))?;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
            .map_err(io_err(dir))?;
        let _lock = lock_dir(dir)?;
        let id_path = dir.join("identity.json");
        let identity = match read_json::<Identity>(&id_path)? {
            Some(i) => i,
            None => {
                let i = Identity {
                    gateway_id: format!("gw_{}", hex(&random_bytes(16))),
                };
                write_json(&id_path, &i)?;
                i
            }
        };
        let cert_path = dir.join("cert.pem");
        let key_path = dir.join("key.pem");
        // Each file appears whole (`write_private`), and the certificate after
        // its key, so the pair is complete only when both exist. A key alone
        // is a creation that did not finish (its certificate was never served
        // or pinned), and a certificate alone cannot be served: either way a
        // new pair replaces what is there.
        let complete = key_path.try_exists().map_err(io_err(&key_path))?
            && cert_path.try_exists().map_err(io_err(&cert_path))?;
        if !complete {
            let ck = rcgen::generate_simple_self_signed(vec!["yahui-hub".to_owned()])
                .map_err(|e| StoreError::Other(format!("certificate generation: {e}")))?;
            write_private(&key_path, ck.key_pair.serialize_pem().as_bytes())?;
            write_private(&cert_path, ck.cert.pem().as_bytes())?;
        }
        let cert_der = crate::tls::load_cert_der(&cert_path)?;
        Ok(HubStore {
            dir: dir.to_owned(),
            gateway_id: identity.gateway_id,
            cert_der,
        })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn gateway_id(&self) -> &str {
        &self.gateway_id
    }

    /// SHA-256 (hex) of the certificate DER; what devices pin.
    pub fn cert_sha256(&self) -> String {
        sha256_hex(&self.cert_der)
    }

    pub fn cert_path(&self) -> PathBuf {
        self.dir.join("cert.pem")
    }

    pub fn key_path(&self) -> PathBuf {
        self.dir.join("key.pem")
    }

    pub fn devices_path(&self) -> PathBuf {
        self.dir.join(DEVICES)
    }

    pub fn load_devices(&self) -> Result<DeviceFile, StoreError> {
        read_or_default(&self.devices_path())
    }

    /// Registries copied from the hubs that manage this machine (step 2:
    /// `replicas/<manager gateway id>.json`, written by `machine-hub sync`).
    pub fn replicas_dir(&self) -> PathBuf {
        self.dir.join("replicas")
    }

    /// Every device this hub accepts: its own registry, then each replica.
    pub fn load_registry(&self) -> Result<DeviceFile, StoreError> {
        let mut all = self.load_devices()?;
        for (_, f) in self.load_replicas() {
            all.devices.extend(f.devices);
        }
        Ok(all)
    }

    /// The replicas by manager gateway id (unreadable files are skipped).
    pub fn load_replicas(&self) -> Vec<(String, DeviceFile)> {
        let mut out = Vec::new();
        let Ok(rd) = std::fs::read_dir(self.replicas_dir()) else {
            return out;
        };
        let mut paths: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "json"))
            .collect();
        paths.sort();
        for p in paths {
            let manager = p
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            if let Ok(Some(f)) = read_json::<DeviceFile>(&p) {
                out.push((manager, f));
            }
        }
        out
    }

    /// A signature of every registry file (size and mtime), to notice changes.
    pub fn registry_signature(&self) -> Vec<(PathBuf, u64, std::time::SystemTime)> {
        let mut paths = vec![self.devices_path()];
        if let Ok(rd) = std::fs::read_dir(self.replicas_dir()) {
            paths.extend(rd.flatten().map(|e| e.path()));
        }
        paths.sort();
        paths
            .into_iter()
            .filter_map(|p| {
                let m = std::fs::metadata(&p).ok()?;
                Some((
                    p,
                    m.len(),
                    m.modified().unwrap_or(std::time::SystemTime::UNIX_EPOCH),
                ))
            })
            .collect()
    }

    /// Applies a manager's registry when it is newer than the copy held
    /// (by revision). Returns the revision now held. The comparison and the
    /// write happen under the directory's lock, so of two syncs at once the
    /// newer registry stays.
    pub fn apply_replica(&self, manager: &str, file: &DeviceFile) -> Result<u64, StoreError> {
        if !valid_manager(manager) {
            return Err(StoreError::Other(format!("invalid manager id {manager:?}")));
        }
        let dir = self.replicas_dir();
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&dir)
            .map_err(io_err(&dir))?;
        let _lock = lock_dir(&self.dir)?;
        let p = dir.join(format!("{manager}.json"));
        let held = read_json::<DeviceFile>(&p)?.map(|f| f.revision);
        if held.is_some_and(|h| h >= file.revision) {
            return Ok(held.unwrap_or(0));
        }
        write_json(&p, file)?;
        Ok(file.revision)
    }

    /// Forgets a manager's registry (the Mac removed this machine).
    pub fn remove_replica(&self, manager: &str) {
        let _ = std::fs::remove_file(self.replicas_dir().join(format!("{manager}.json")));
    }

    /// The device with this key and the registry that admits it: `None`
    /// for this hub's own, else the manager whose replica it is. A key in
    /// several registries (one device paired with two Macs that manage this
    /// machine) gets the union: admitted while any of them admits it, with
    /// control if any grants control; revoked only when every record is.
    pub fn authenticate(&self, key_sha256: &str) -> Result<(Device, Option<String>), KeyRefusal> {
        let mut regs: Vec<(Option<String>, DeviceFile)> =
            vec![(None, self.load_devices().unwrap_or_default())];
        regs.extend(self.load_replicas().into_iter().map(|(m, f)| (Some(m), f)));
        let mut best: Option<(Device, Option<String>)> = None;
        let mut revoked = false;
        for (m, f) in regs {
            match f.authenticate_key(key_sha256) {
                Ok(d) => {
                    let better = match &best {
                        None => true,
                        Some((b, _)) => {
                            b.permission != Permission::Control
                                && d.permission == Permission::Control
                        }
                    };
                    if better {
                        best = Some((d.clone(), m));
                    }
                }
                Err(KeyRefusal::Revoked) => revoked = true,
                Err(KeyRefusal::Unknown) => {}
            }
        }
        best.ok_or(if revoked {
            KeyRefusal::Revoked
        } else {
            KeyRefusal::Unknown
        })
    }

    /// The relays of the hubs that manage this machine (step 3 with
    /// several managers: each listens under its own id), by manager.
    pub fn relays_dir(&self) -> PathBuf {
        self.dir.join("relays")
    }

    pub fn load_manager_relays(&self) -> Vec<(String, RelaySettings)> {
        let mut out = Vec::new();
        let Ok(rd) = std::fs::read_dir(self.relays_dir()) else {
            return out;
        };
        let mut paths: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "json"))
            .collect();
        paths.sort();
        for p in paths {
            let manager = p
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            if let Ok(Some(r)) = read_json::<RelaySettings>(&p) {
                out.push((manager, r));
            }
        }
        out
    }

    /// Reads the file `name` with `read`, lets `f` change the value and
    /// writes it back with `write` when it changed, all under the
    /// directory's lock: a change made at the same time by another thread or
    /// process (the running hub recording a pairing while a command revokes
    /// a device) is read before this one is written, never overwritten by
    /// it. `f` runs under the lock, so a store call in it that takes the
    /// lock fails.
    fn change_file<T, R>(
        &self,
        name: &str,
        read: impl FnOnce(&Path) -> Result<T, StoreError>,
        write: impl FnOnce(&Path, &T) -> Result<(), StoreError>,
        f: impl FnOnce(&mut T) -> Result<R, StoreError>,
    ) -> Result<R, StoreError>
    where
        T: Clone + PartialEq,
    {
        let _lock = lock_dir(&self.dir)?;
        let path = self.dir.join(name);
        let mut value = read(&path)?;
        let before = value.clone();
        let out = f(&mut value)?;
        if value != before {
            write(&path, &value)?;
        }
        Ok(out)
    }

    /// [`HubStore::change_file`] of a JSON file.
    fn change_json<T, R>(
        &self,
        name: &str,
        read: impl FnOnce(&Path) -> Result<T, StoreError>,
        f: impl FnOnce(&mut T) -> Result<R, StoreError>,
    ) -> Result<R, StoreError>
    where
        T: Serialize + Clone + PartialEq,
    {
        self.change_file(name, read, write_json, f)
    }

    /// Reads, changes and writes the registry under the lock (a new revision).
    fn change_devices<T>(
        &self,
        f: impl FnOnce(&mut DeviceFile) -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        self.change_json(DEVICES, read_or_default, |file: &mut DeviceFile| {
            let out = f(file)?;
            file.revision += 1;
            Ok(out)
        })
    }

    /// Records a device's public key (DER SubjectPublicKeyInfo). The same
    /// key paired again keeps its record and takes the new name and
    /// permission; a key that was revoked gets a new record.
    pub fn add_device(
        &self,
        name: &str,
        kind: &str,
        permission: Permission,
        spki_der: &[u8],
    ) -> Result<Device, StoreError> {
        let key_sha256 = sha256_hex(spki_der);
        self.change_devices(|f| {
            if let Some(d) = f
                .devices
                .iter_mut()
                .find(|d| d.key_sha256 == key_sha256 && !d.is_revoked())
            {
                d.name = name.to_owned();
                d.kind = kind.to_owned();
                d.permission = permission;
                return Ok(d.clone());
            }
            let d = Device {
                id: format!("dev_{}", hex(&random_bytes(8))),
                name: name.to_owned(),
                kind: kind.to_owned(),
                permission,
                public_key: base64::engine::general_purpose::STANDARD.encode(spki_der),
                key_sha256,
                created_at_unix: now_unix(),
                revoked_at_unix: None,
            };
            f.devices.push(d.clone());
            Ok(d)
        })
    }

    /// Renames a device (a new revision: the machines get the new name).
    pub fn rename_device(&self, id: &str, name: &str) -> Result<Device, StoreError> {
        let name: String = name.trim().chars().take(64).collect();
        if name.is_empty() {
            return Err(StoreError::Other("a device needs a name".into()));
        }
        self.change_devices(|f| {
            let d = f
                .devices
                .iter_mut()
                .find(|d| d.id == id && !d.is_revoked())
                .ok_or_else(|| StoreError::NoDevice(id.to_owned()))?;
            d.name = name;
            Ok(d.clone())
        })
    }

    /// Marks a device revoked (kept so the revocation can be replicated
    /// and the id is never reused). Revoking twice keeps the first time.
    pub fn revoke_device(&self, id: &str) -> Result<Device, StoreError> {
        self.change_devices(|f| {
            let d = f
                .devices
                .iter_mut()
                .find(|d| d.id == id)
                .ok_or_else(|| StoreError::NoDevice(id.to_owned()))?;
            if d.revoked_at_unix.is_none() {
                d.revoked_at_unix = Some(now_unix());
            }
            Ok(d.clone())
        })
    }

    /// When each device was last connected, by device id.
    pub fn load_activity(&self) -> BTreeMap<String, DeviceActivity> {
        read_or_reset(&self.dir.join(ACTIVITY))
    }

    /// Reads, changes and writes `device-activity.json` under the lock.
    pub fn change_activity<R>(
        &self,
        f: impl FnOnce(&mut BTreeMap<String, DeviceActivity>) -> R,
    ) -> Result<R, StoreError> {
        self.change_json(ACTIVITY, |p| Ok(read_or_reset(p)), |a| Ok(f(a)))
    }

    pub fn load_listen(&self) -> ListenSettings {
        read_or_reset(&self.dir.join(LISTEN))
    }

    /// Reads, changes and writes `listen.json` under the lock.
    pub fn change_listen<R>(
        &self,
        f: impl FnOnce(&mut ListenSettings) -> R,
    ) -> Result<R, StoreError> {
        self.change_json(LISTEN, |p| Ok(read_or_reset(p)), |l| Ok(f(l)))
    }

    pub fn load_relay(&self) -> Option<RelaySettings> {
        read_json(&self.dir.join(RELAY)).ok().flatten()
    }

    /// Reads, changes and writes a relay setting under the lock: this hub's
    /// own (`manager` `None`, `relay.json`) or a managing hub's
    /// (`relays/<manager>.json`). `None` is no relay: the file is removed. A
    /// file that cannot be read counts as none.
    pub fn change_relay<R>(
        &self,
        manager: Option<&str>,
        f: impl FnOnce(&mut Option<RelaySettings>) -> R,
    ) -> Result<R, StoreError> {
        let name = match manager {
            None => RELAY.to_owned(),
            Some(m) if valid_manager(m) => {
                let dir = self.relays_dir();
                std::fs::DirBuilder::new()
                    .recursive(true)
                    .mode(0o700)
                    .create(&dir)
                    .map_err(io_err(&dir))?;
                format!("relays/{m}.json")
            }
            Some(m) => return Err(StoreError::Other(format!("invalid manager id {m:?}"))),
        };
        let write = |p: &Path, r: &Option<RelaySettings>| match r {
            Some(r) => write_json(p, r),
            None => match std::fs::remove_file(p) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(StoreError::Io(p.to_owned(), e)),
            },
        };
        self.change_file(&name, |p| Ok(read_json(p).ok().flatten()), write, |r| Ok(f(r)))
    }

    pub fn load_machine_cache(&self) -> BTreeMap<String, String> {
        read_or_reset(&self.dir.join(MACHINES))
    }

    /// Reads, changes and writes `machines.json` under the lock.
    pub fn change_machine_cache<R>(
        &self,
        f: impl FnOnce(&mut BTreeMap<String, String>) -> R,
    ) -> Result<R, StoreError> {
        self.change_json(MACHINES, |p| Ok(read_or_reset(p)), |m| Ok(f(m)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_and_registry_persist_privately() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("hub");
        let s = HubStore::open(&dir).unwrap();
        let mode = std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);
        for f in ["identity.json", "cert.pem", "key.pem"] {
            let m = std::fs::metadata(dir.join(f)).unwrap().permissions().mode() & 0o777;
            assert_eq!(m, 0o600, "{f}");
        }
        let spki = b"not really a key, any bytes do for the store";
        let d = s
            .add_device("phone", "iPhone", Permission::Read, spki)
            .unwrap();
        let m = std::fs::metadata(s.devices_path())
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(m & 0o777, 0o600);

        let s2 = HubStore::open(&dir).unwrap();
        assert_eq!(s2.gateway_id(), s.gateway_id());
        assert_eq!(s2.cert_sha256(), s.cert_sha256());
        let f = s2.load_devices().unwrap();
        assert_eq!(f.revision, 1);
        assert_eq!(f.authenticate_key(&d.key_sha256).unwrap().name, "phone");
        assert_eq!(
            f.authenticate_key(&sha256_hex(b"other")),
            Err(KeyRefusal::Unknown)
        );
        // The same key again: same record, new name and permission.
        let again = s2
            .add_device("phone 2", "iPhone", Permission::Control, spki)
            .unwrap();
        assert_eq!(again.id, d.id);
        assert_eq!(again.permission, Permission::Control);
        s2.revoke_device(&d.id).unwrap();
        let f = s2.load_devices().unwrap();
        assert_eq!(f.revision, 3);
        assert_eq!(f.authenticate_key(&d.key_sha256), Err(KeyRefusal::Revoked));
        assert!(!f.is_active(&d.id));
        // Paired again after a revocation: a new record; the old one stays revoked.
        let new = s2
            .add_device("phone", "iPhone", Permission::Read, spki)
            .unwrap();
        assert_ne!(new.id, d.id);
        let f = s2.load_devices().unwrap();
        assert_eq!(f.authenticate_key(&d.key_sha256).unwrap().id, new.id);
        assert!(f.get(&d.id).unwrap().is_revoked());
    }

    #[test]
    fn concurrent_first_opens_agree_on_one_identity_and_pair() {
        const THREADS: usize = 16;
        for round in 0..20 {
            let t = tempfile::tempdir().unwrap();
            let dir = t.path().join("hub");
            let start = std::sync::Barrier::new(THREADS);
            let opened: Vec<HubStore> = std::thread::scope(|s| {
                let hs: Vec<_> = (0..THREADS)
                    .map(|_| {
                        s.spawn(|| {
                            start.wait();
                            HubStore::open(&dir)
                        })
                    })
                    .collect();
                hs.into_iter().map(|h| h.join().unwrap().unwrap()).collect()
            });
            // The pair on disk is one the hub can serve...
            let s = HubStore::open(&dir).unwrap();
            if let Err(e) = crate::tls::acceptor(&s, Default::default()) {
                panic!("round {round}: {e}");
            }
            // ...and every caller got that certificate and one gateway id.
            for o in &opened {
                assert_eq!(o.cert_sha256(), s.cert_sha256(), "round {round}");
                assert_eq!(o.gateway_id(), s.gateway_id(), "round {round}");
            }
        }
    }

    #[test]
    fn concurrent_registry_changes_keep_every_device() {
        // Each thread opens its own handle, as the running hub and a
        // command would in two processes, and registers its own device.
        const THREADS: usize = 16;
        for round in 0..20 {
            let t = tempfile::tempdir().unwrap();
            let dir = t.path().join("hub");
            HubStore::open(&dir).unwrap();
            let start = std::sync::Barrier::new(THREADS);
            let added: Vec<Device> = std::thread::scope(|s| {
                let hs: Vec<_> = (0..THREADS)
                    .map(|i| {
                        let (dir, start) = (&dir, &start);
                        s.spawn(move || {
                            let store = HubStore::open(dir).unwrap();
                            start.wait();
                            store
                                .add_device(
                                    &format!("device {i}"),
                                    "cli",
                                    Permission::Read,
                                    format!("key {i}").as_bytes(),
                                )
                                .unwrap()
                        })
                    })
                    .collect();
                hs.into_iter().map(|h| h.join().unwrap()).collect()
            });
            let f = HubStore::open(&dir).unwrap().load_devices().unwrap();
            for d in &added {
                assert_eq!(f.get(&d.id), Some(d), "round {round}");
            }
            assert_eq!(f.devices.len(), THREADS, "round {round}");
            assert_eq!(f.revision, THREADS as u64, "round {round}");
        }
    }

    #[test]
    fn concurrent_replica_applies_keep_the_newest() {
        const THREADS: u64 = 16;
        for round in 0..20 {
            let t = tempfile::tempdir().unwrap();
            let dir = t.path().join("hub");
            HubStore::open(&dir).unwrap();
            let start = std::sync::Barrier::new(THREADS as usize);
            std::thread::scope(|s| {
                for revision in 1..=THREADS {
                    let (dir, start) = (&dir, &start);
                    s.spawn(move || {
                        let store = HubStore::open(dir).unwrap();
                        let file = DeviceFile {
                            revision,
                            devices: Vec::new(),
                        };
                        start.wait();
                        store.apply_replica("gw_a", &file).unwrap();
                    });
                }
            });
            let held = HubStore::open(&dir).unwrap().load_replicas();
            assert_eq!(held.len(), 1, "round {round}");
            assert_eq!(held[0].1.revision, THREADS, "round {round}");
        }
    }

    #[test]
    fn a_change_that_takes_the_lock_again_fails_at_once() {
        // A second `flock` from the thread that holds one would wait for
        // itself forever; it fails instead, and the lock is free afterwards.
        let t = tempfile::tempdir().unwrap();
        let s = HubStore::open(&t.path().join("hub")).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let nested = s.change_devices(|_| {
                Ok([
                    s.add_device("nested", "cli", Permission::Read, b"key")
                        .is_err(),
                    HubStore::open(s.dir()).is_err(),
                ])
            });
            let after = s.add_device("after", "cli", Permission::Read, b"key");
            let _ = tx.send((nested.map_err(|e| e.to_string()), after.is_ok()));
        });
        let (nested, after) = rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("the nested call waited for the lock its own thread holds");
        assert_eq!(nested.unwrap(), [true, true]);
        assert!(after);
    }

    const THREADS: usize = 16;

    /// Makes `change(handle, i)` in each of [`THREADS`] threads at the same
    /// moment, each on its own handle as the running hub and a command
    /// would in two processes; returns a handle opened afterwards.
    fn changed_at_once(dir: &Path, change: impl Fn(&HubStore, usize) + Sync) -> HubStore {
        HubStore::open(dir).unwrap();
        let start = std::sync::Barrier::new(THREADS);
        std::thread::scope(|s| {
            for i in 0..THREADS {
                let (change, start) = (&change, &start);
                s.spawn(move || {
                    let store = HubStore::open(dir).unwrap();
                    start.wait();
                    change(&store, i);
                });
            }
        });
        HubStore::open(dir).unwrap()
    }

    #[test]
    fn concurrent_activity_changes_keep_every_device() {
        for round in 0..20 {
            let t = tempfile::tempdir().unwrap();
            let s = changed_at_once(&t.path().join("hub"), |store, i| {
                let seen = DeviceActivity {
                    last_seen_unix: i as u64,
                    via: format!("192.0.2.{i}:7443"),
                };
                store
                    .change_activity(|a| a.insert(format!("dev_{i}"), seen))
                    .unwrap();
            });
            let a = s.load_activity();
            assert_eq!(a.len(), THREADS, "round {round}");
            for i in 0..THREADS {
                assert_eq!(
                    a[&format!("dev_{i}")].last_seen_unix,
                    i as u64,
                    "round {round}"
                );
            }
        }
    }

    #[test]
    fn concurrent_listen_changes_keep_every_change() {
        // Each change moves the port up by one: a lost one leaves it lower.
        for round in 0..20 {
            let t = tempfile::tempdir().unwrap();
            let s = changed_at_once(&t.path().join("hub"), |store, _| {
                store.change_listen(|l| l.port += 1).unwrap();
            });
            assert_eq!(
                s.load_listen().port,
                DEFAULT_PORT + THREADS as u16,
                "round {round}"
            );
        }
    }

    #[test]
    fn concurrent_machine_cache_changes_keep_every_machine() {
        for round in 0..20 {
            let t = tempfile::tempdir().unwrap();
            let s = changed_at_once(&t.path().join("hub"), |store, i| {
                store
                    .change_machine_cache(|m| m.insert(format!("machine-{i}"), format!("m_{i}")))
                    .unwrap();
            });
            let m = s.load_machine_cache();
            assert_eq!(m.len(), THREADS, "round {round}");
            for i in 0..THREADS {
                assert_eq!(
                    m[&format!("machine-{i}")],
                    format!("m_{i}"),
                    "round {round}"
                );
            }
        }
    }

    #[test]
    fn listening_is_off_until_the_owner_turns_it_on() {
        let t = tempfile::tempdir().unwrap();
        let s = HubStore::open(t.path()).unwrap();
        assert_eq!(s.load_listen(), ListenSettings::default());
        assert!(!s.load_listen().enabled);
        // A change to what is already there writes nothing.
        s.change_listen(|l| l.enabled = false).unwrap();
        assert!(!t.path().join(LISTEN).exists());
        s.change_listen(|l| {
            l.enabled = true;
            l.port = 9;
        })
        .unwrap();
        assert!(s.load_listen().enabled);
    }

    #[test]
    fn a_damaged_setting_is_replaced_by_a_change_and_a_damaged_registry_is_not() {
        let t = tempfile::tempdir().unwrap();
        let s = HubStore::open(t.path()).unwrap();
        std::fs::write(t.path().join(LISTEN), "{").unwrap();
        std::fs::write(s.devices_path(), "{").unwrap();
        assert_eq!(s.load_listen(), ListenSettings::default());
        s.change_listen(|l| l.enabled = true).unwrap();
        assert!(s.load_listen().enabled);
        assert!(matches!(
            s.add_device("phone", "iPhone", Permission::Read, b"key"),
            Err(StoreError::Invalid(..))
        ));
        assert_eq!(std::fs::read(s.devices_path()).unwrap(), b"{");
    }

    fn dev(id: &str, key: &str, p: Permission, revoked: bool) -> Device {
        Device {
            id: id.into(),
            name: id.into(),
            kind: "cli".into(),
            permission: p,
            public_key: String::new(),
            key_sha256: key.into(),
            created_at_unix: 0,
            revoked_at_unix: revoked.then_some(1),
        }
    }

    #[test]
    fn two_managers_registries_are_a_union_and_say_where_a_device_comes_from() {
        let t = tempfile::tempdir().unwrap();
        let s = HubStore::open(t.path()).unwrap();
        let file = |d: Vec<Device>| DeviceFile {
            revision: 1,
            devices: d,
        };
        // Mac A: the phone (read) and a laptop (revoked); Mac B: the same
        // phone key with control, and its own tablet.
        s.apply_replica(
            "gw_a",
            &file(vec![
                dev("dev_pa", "aa", Permission::Read, false),
                dev("dev_la", "bb", Permission::Control, true),
            ]),
        )
        .unwrap();
        s.apply_replica(
            "gw_b",
            &file(vec![
                dev("dev_pb", "aa", Permission::Control, false),
                dev("dev_tb", "cc", Permission::Read, false),
            ]),
        )
        .unwrap();
        let (d, m) = s.authenticate("aa").unwrap();
        assert_eq!(
            (d.id.as_str(), d.permission.clone(), m.as_deref()),
            ("dev_pb", Permission::Control, Some("gw_b"))
        );
        let (d, m) = s.authenticate("cc").unwrap();
        assert_eq!((d.id.as_str(), m.as_deref()), ("dev_tb", Some("gw_b")));
        assert_eq!(s.authenticate("bb").unwrap_err(), KeyRefusal::Revoked);
        assert_eq!(s.authenticate("dd").unwrap_err(), KeyRefusal::Unknown);
        // Mac B leaves: its devices go, Mac A's stay.
        s.remove_replica("gw_b");
        let (d, m) = s.authenticate("aa").unwrap();
        assert_eq!((d.id.as_str(), m.as_deref()), ("dev_pa", Some("gw_a")));
        assert_eq!(s.authenticate("cc").unwrap_err(), KeyRefusal::Unknown);
        // Relays per manager.
        let r = RelaySettings {
            url: "https://relay.example.invalid".into(),
            token: "t".repeat(43),
            relay_id: "0".repeat(32),
            enabled: true,
        };
        s.change_relay(Some("gw_a"), |x| *x = Some(r.clone()))
            .unwrap();
        assert_eq!(s.load_manager_relays(), vec![("gw_a".to_owned(), r)]);
        assert_eq!(s.load_relay(), None);
        assert!(s.change_relay(Some("../x"), |x| *x = None).is_err());
        s.change_relay(Some("gw_a"), |x| *x = None).unwrap();
        assert!(s.load_manager_relays().is_empty());
    }

    #[test]
    fn concurrent_relay_changes_keep_every_change() {
        // Each change adds one character to the credential, of this hub's
        // own relay and of a manager's: a lost one leaves it shorter.
        let start = RelaySettings {
            url: "https://relay.example.invalid".into(),
            token: "t".repeat(16),
            relay_id: "0".repeat(32),
            enabled: true,
        };
        for round in 0..20 {
            let t = tempfile::tempdir().unwrap();
            let dir = t.path().join("hub");
            let first = HubStore::open(&dir).unwrap();
            for m in [None, Some("gw_a")] {
                first.change_relay(m, |r| *r = Some(start.clone())).unwrap();
            }
            let s = changed_at_once(&dir, |store, i| {
                let m = (i % 2 == 1).then_some("gw_a");
                store
                    .change_relay(m, |r| r.as_mut().unwrap().token.push('x'))
                    .unwrap();
            });
            let own = s.load_relay().unwrap();
            let theirs = &s.load_manager_relays()[0].1;
            assert_eq!(own.token.len(), 16 + THREADS / 2, "round {round}");
            assert_eq!(theirs.token.len(), 16 + THREADS / 2, "round {round}");
            assert_eq!(own.relay_id, start.relay_id);
        }
    }

    #[test]
    fn a_relay_set_to_none_removes_its_file() {
        let t = tempfile::tempdir().unwrap();
        let s = HubStore::open(t.path()).unwrap();
        let r = RelaySettings {
            url: "https://relay.example.invalid".into(),
            token: "t".repeat(16),
            relay_id: "0".repeat(32),
            enabled: true,
        };
        s.change_relay(None, |x| *x = Some(r.clone())).unwrap();
        assert!(t.path().join(RELAY).is_file());
        // Unchanged: nothing written; `take` says what was there.
        assert_eq!(s.change_relay(None, |x| x.clone()).unwrap(), Some(r.clone()));
        assert!(s.change_relay(None, |x| x.take().is_some()).unwrap());
        assert!(!t.path().join(RELAY).exists());
        assert!(!s.change_relay(None, |x| x.take().is_some()).unwrap());
        // A damaged file counts as none and is replaced by the next setting.
        std::fs::write(t.path().join(RELAY), "{").unwrap();
        assert_eq!(s.load_relay(), None);
        assert!(!s.change_relay(None, |x| x.take().is_some()).unwrap());
        s.change_relay(None, |x| *x = Some(r.clone())).unwrap();
        assert_eq!(s.load_relay(), Some(r));
    }
}
