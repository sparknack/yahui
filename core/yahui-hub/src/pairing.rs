//! Pairing windows (docs/02-gateway/02.07 "Pairing").
//!
//! The owner opens a window on the hub's local socket (`pairing.start`):
//! the hub makes a one-time code (128 random bits, Crockford base32) and
//! keeps only its SHA-256, with the permission the owner chose, an expiry
//! and the owner connection that opened it. The code works once, until it
//! expires, and only while that owner connection lives: closing the Mac's
//! sheet (or the app ending) withdraws it. Wrong codes are rate limited.

use crate::store::{hex, now_unix, random_bytes, Device};
use sha2::{Digest, Sha256};
use std::time::{Duration, Instant};
use yahui_protocol::jsonrpc::Permission;

/// How long a pairing code works unless the owner said otherwise.
pub const DEFAULT_TTL: Duration = Duration::from_secs(5 * 60);
/// How long a claim through the relay waits for the owner's approval.
pub const APPROVAL_TIMEOUT: Duration = Duration::from_secs(60);
/// How long a finished window is remembered (for `pairing.status` and to
/// tell a used or expired code from an unknown one).
const KEEP_FINISHED: Duration = Duration::from_secs(15 * 60);
/// Wrong codes allowed per minute before every claim is refused for the
/// rest of that minute.
const MAX_FAILURES_PER_MINUTE: usize = 10;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WindowState {
    Pending,
    /// A claim through the relay waits for the owner's decision (docs 02.08
    /// "Pairing through the relay"); the code is spent already.
    Approval(Box<Approval>),
    Paired(Box<Device>),
    Cancelled,
    /// A claim was declined: by the owner (`declined`), for want of an
    /// answer in time (`timeout`) or because the device left (`device_gone`).
    Declined(&'static str),
}

/// A claim waiting for the owner: who asks, and until when.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Approval {
    pub name: String,
    pub kind: String,
    /// How the claim arrived: `relay`.
    pub via: &'static str,
    /// When it is declined unless the owner answered (Unix seconds).
    pub expires_at_unix: u64,
}

#[derive(Debug)]
struct Window {
    id: String,
    code_sha256: [u8; 32],
    permission: Permission,
    owner_conn: u64,
    expires: Instant,
    expires_unix: u64,
    state: WindowState,
    finished: Option<Instant>,
}

/// What `pairing.status` reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Pending { expires_at_unix: u64 },
    Approval(Box<Approval>),
    Paired(Box<Device>),
    Expired,
    Cancelled,
    Declined(&'static str),
    Unknown,
}

/// Why a claim is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClaimRefusal {
    /// No window has this code (mistyped, or forgotten long ago).
    Unknown,
    Expired,
    /// The code was used already.
    Used,
    /// The owner withdrew it (the sheet closed).
    Cancelled,
    /// Too many wrong codes just now.
    TooManyAttempts,
}

impl ClaimRefusal {
    pub fn reason(self) -> &'static str {
        match self {
            ClaimRefusal::Unknown => "unknown",
            ClaimRefusal::Expired => "expired",
            ClaimRefusal::Used => "used",
            ClaimRefusal::Cancelled => "cancelled",
            ClaimRefusal::TooManyAttempts => "too_many_attempts",
        }
    }
}

/// A window the device may claim: its permission, for the registry.
pub struct Claim {
    pub window_id: String,
    pub permission: Permission,
}

#[derive(Debug, Default)]
pub struct Book {
    windows: Vec<Window>,
    failures: Vec<Instant>,
}

fn digest(code: &str) -> [u8; 32] {
    Sha256::digest(normalize(code).as_bytes()).into()
}

/// Codes are compared without case, spaces or dashes, and with the
/// letters Crockford base32 never uses read as the digits they look like
/// (the relay rendezvous is derived from the same reading).
fn normalize(code: &str) -> String {
    yahui_relay::pairing::normalize_code(code)
}

const CROCKFORD: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// 16 random bytes in Crockford base32 (26 characters).
fn new_code() -> String {
    let bytes = random_bytes(16);
    let mut out = String::new();
    let mut acc: u32 = 0;
    let mut bits = 0;
    for b in bytes {
        acc = (acc << 8) | b as u32;
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(CROCKFORD[((acc >> bits) & 31) as usize] as char);
        }
    }
    if bits > 0 {
        out.push(CROCKFORD[((acc << (5 - bits)) & 31) as usize] as char);
    }
    out
}

fn ct_eq(a: &[u8; 32], b: &[u8; 32]) -> bool {
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

impl Book {
    fn sweep(&mut self, now: Instant) {
        self.windows.retain(|w| {
            w.finished
                .is_none_or(|f| now.duration_since(f) < KEEP_FINISHED)
        });
        for w in &mut self.windows {
            if w.finished.is_none() && now >= w.expires {
                w.finished = Some(w.expires);
            }
        }
        self.failures
            .retain(|t| now.duration_since(*t) < Duration::from_secs(60));
    }

    /// Opens a window; returns its id, the code (shown once, in the QR
    /// code) and the expiry (Unix seconds).
    pub fn start(
        &mut self,
        permission: Permission,
        owner_conn: u64,
        ttl: Duration,
    ) -> (String, String, u64) {
        let now = Instant::now();
        self.sweep(now);
        let code = new_code();
        let id = format!("pair_{}", hex(&random_bytes(8)));
        let expires_unix = now_unix() + ttl.as_secs().max(1);
        self.windows.push(Window {
            id: id.clone(),
            code_sha256: digest(&code),
            permission,
            owner_conn,
            expires: now + ttl,
            expires_unix,
            state: WindowState::Pending,
            finished: None,
        });
        (id, code, expires_unix)
    }

    pub fn status(&mut self, id: &str) -> Status {
        let now = Instant::now();
        self.sweep(now);
        let Some(w) = self.windows.iter().find(|w| w.id == id) else {
            return Status::Unknown;
        };
        match &w.state {
            WindowState::Paired(d) => Status::Paired(d.clone()),
            WindowState::Approval(a) => Status::Approval(a.clone()),
            WindowState::Declined(r) => Status::Declined(r),
            WindowState::Cancelled => Status::Cancelled,
            WindowState::Pending if now >= w.expires => Status::Expired,
            WindowState::Pending => Status::Pending {
                expires_at_unix: w.expires_unix,
            },
        }
    }

    /// Whether a code can be claimed now (an unknown key may then finish
    /// the TLS handshake, to send its claim).
    pub fn any_open(&mut self) -> bool {
        let now = Instant::now();
        self.sweep(now);
        self.windows
            .iter()
            .any(|w| w.state == WindowState::Pending && w.finished.is_none() && now < w.expires)
    }

    /// Withdraws one window (`pairing.cancel`). Returns whether it was pending.
    pub fn cancel(&mut self, id: &str) -> bool {
        let now = Instant::now();
        self.sweep(now);
        match self.windows.iter_mut().find(|w| w.id == id) {
            Some(w) if w.state == WindowState::Pending && w.finished.is_none() => {
                w.state = WindowState::Cancelled;
                w.finished = Some(now);
                true
            }
            _ => false,
        }
    }

    /// Withdraws every pending window an owner connection opened (it
    /// ended); returns the ids of those it withdrew or whose claim waited
    /// for approval (that claim is then declined by the caller).
    pub fn cancel_owned(&mut self, owner_conn: u64) -> Vec<String> {
        let now = Instant::now();
        let mut ids = Vec::new();
        for w in self
            .windows
            .iter_mut()
            .filter(|w| w.owner_conn == owner_conn)
        {
            match w.state {
                WindowState::Pending => {
                    w.state = WindowState::Cancelled;
                    if w.finished.is_none() {
                        w.finished = Some(now);
                    }
                    ids.push(w.id.clone());
                }
                WindowState::Approval(_) => ids.push(w.id.clone()),
                _ => {}
            }
        }
        ids
    }

    /// The owner connection that opened window `id`.
    pub fn owner_of(&self, id: &str) -> Option<u64> {
        self.windows
            .iter()
            .find(|w| w.id == id)
            .map(|w| w.owner_conn)
    }

    /// A reserved claim now waits for the owner (a claim through the relay).
    pub fn await_approval(&mut self, window_id: &str, a: Approval) {
        if let Some(w) = self.windows.iter_mut().find(|w| w.id == window_id) {
            w.state = WindowState::Approval(Box::new(a));
        }
    }

    /// A claim that waited for approval was declined (`reason`).
    pub fn decline(&mut self, window_id: &str, reason: &'static str) {
        if let Some(w) = self
            .windows
            .iter_mut()
            .find(|w| w.id == window_id && matches!(w.state, WindowState::Approval(_)))
        {
            w.state = WindowState::Declined(reason);
        }
    }

    /// Checks a code. On success the window is reserved for this claim: it
    /// can no longer be used, and [`Book::complete`] records the device.
    pub fn claim(&mut self, code: &str) -> Result<Claim, ClaimRefusal> {
        self.claim_for(code, None)
    }

    /// [`Book::claim`] where only window `only` may match (a claim on the
    /// relay rendezvous of that window): a code of another window counts as
    /// unknown and reserves nothing.
    pub fn claim_for(&mut self, code: &str, only: Option<&str>) -> Result<Claim, ClaimRefusal> {
        let now = Instant::now();
        self.sweep(now);
        if self.failures.len() >= MAX_FAILURES_PER_MINUTE {
            return Err(ClaimRefusal::TooManyAttempts);
        }
        let d = digest(code);
        // Every window is compared, in constant time each.
        let mut hit = None;
        for (i, w) in self.windows.iter().enumerate() {
            if ct_eq(&w.code_sha256, &d) {
                hit = Some(i);
            }
        }
        let hit = hit.filter(|i| only.is_none_or(|o| self.windows[*i].id == o));
        let Some(i) = hit else {
            self.failures.push(now);
            return Err(ClaimRefusal::Unknown);
        };
        let w = &mut self.windows[i];
        match w.state {
            WindowState::Paired(_) | WindowState::Approval(_) | WindowState::Declined(_) => {
                Err(ClaimRefusal::Used)
            }
            WindowState::Cancelled => Err(ClaimRefusal::Cancelled),
            WindowState::Pending if now >= w.expires => Err(ClaimRefusal::Expired),
            WindowState::Pending => {
                // Reserved: a second claim racing this one sees it used.
                w.finished = Some(now);
                w.state = WindowState::Cancelled;
                Ok(Claim {
                    window_id: w.id.clone(),
                    permission: w.permission.clone(),
                })
            }
        }
    }

    /// Records the device a successful claim registered.
    pub fn complete(&mut self, window_id: &str, device: Device) {
        if let Some(w) = self.windows.iter_mut().find(|w| w.id == window_id) {
            w.state = WindowState::Paired(Box::new(device));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device() -> Device {
        Device {
            id: "dev_1".into(),
            name: "phone".into(),
            kind: "iPhone".into(),
            permission: Permission::Read,
            public_key: String::new(),
            key_sha256: String::new(),
            created_at_unix: 0,
            revoked_at_unix: None,
        }
    }

    #[test]
    fn a_code_works_once() {
        let mut b = Book::default();
        let (id, code, _) = b.start(Permission::Read, 1, DEFAULT_TTL);
        assert_eq!(code.len(), 26);
        assert!(matches!(b.status(&id), Status::Pending { .. }));
        let c = b.claim(&code.to_lowercase()).unwrap();
        assert_eq!(c.permission, Permission::Read);
        assert_eq!(b.claim(&code).err(), Some(ClaimRefusal::Cancelled));
        b.complete(&c.window_id, device());
        assert_eq!(b.claim(&code).err(), Some(ClaimRefusal::Used));
        assert!(matches!(b.status(&id), Status::Paired(_)));
    }

    #[test]
    fn expired_cancelled_and_unknown_codes_are_refused() {
        let mut b = Book::default();
        let (_, code, _) = b.start(Permission::Control, 1, Duration::from_millis(1));
        std::thread::sleep(Duration::from_millis(5));
        assert_eq!(b.claim(&code).err(), Some(ClaimRefusal::Expired));
        let (id2, code2, _) = b.start(Permission::Control, 7, DEFAULT_TTL);
        b.cancel_owned(7);
        assert_eq!(b.claim(&code2).err(), Some(ClaimRefusal::Cancelled));
        assert_eq!(b.status(&id2), Status::Cancelled);
        let (id3, code3, _) = b.start(Permission::Control, 8, DEFAULT_TTL);
        assert!(b.cancel(&id3));
        assert_eq!(b.claim(&code3).err(), Some(ClaimRefusal::Cancelled));
        assert_eq!(b.claim("NOPE").err(), Some(ClaimRefusal::Unknown));
    }

    #[test]
    fn a_relay_claim_names_its_window_and_waits_for_the_owner() {
        let mut b = Book::default();
        let (w1, c1, _) = b.start(Permission::Read, 1, DEFAULT_TTL);
        let (w2, c2, _) = b.start(Permission::Control, 1, DEFAULT_TTL);
        // On window 1's rendezvous, window 2's code is unknown and spends nothing.
        assert_eq!(
            b.claim_for(&c2, Some(&w1)).err(),
            Some(ClaimRefusal::Unknown)
        );
        assert!(matches!(b.status(&w2), Status::Pending { .. }));
        let c = b.claim_for(&c1, Some(&w1)).unwrap();
        assert_eq!(c.window_id, w1);
        let a = Approval {
            name: "Phone".into(),
            kind: "iPhone".into(),
            via: "relay",
            expires_at_unix: 9,
        };
        b.await_approval(&w1, a.clone());
        assert_eq!(b.status(&w1), Status::Approval(Box::new(a)));
        // Spent while it waits.
        assert_eq!(b.claim(&c1).err(), Some(ClaimRefusal::Used));
        assert_eq!(b.owner_of(&w1), Some(1));
        b.decline(&w1, "declined");
        assert_eq!(b.status(&w1), Status::Declined("declined"));
        assert_eq!(b.claim(&c1).err(), Some(ClaimRefusal::Used));
        // The owner leaving reports the pending window and the waiting one.
        let (w3, c3, _) = b.start(Permission::Read, 2, DEFAULT_TTL);
        let (w4, _, _) = b.start(Permission::Read, 2, DEFAULT_TTL);
        b.claim(&c3).unwrap();
        b.await_approval(
            &w3,
            Approval {
                name: String::new(),
                kind: String::new(),
                via: "relay",
                expires_at_unix: 0,
            },
        );
        let mut ids = b.cancel_owned(2);
        ids.sort();
        let mut want = vec![w3, w4];
        want.sort();
        assert_eq!(ids, want);
    }

    #[test]
    fn wrong_codes_are_rate_limited() {
        let mut b = Book::default();
        let (_, code, _) = b.start(Permission::Read, 1, DEFAULT_TTL);
        for _ in 0..MAX_FAILURES_PER_MINUTE {
            assert_eq!(b.claim("WRONG").err(), Some(ClaimRefusal::Unknown));
        }
        assert_eq!(b.claim(&code).err(), Some(ClaimRefusal::TooManyAttempts));
    }

    #[test]
    fn codes_are_random_and_forgiving_to_read() {
        let a = new_code();
        assert_ne!(a, new_code());
        assert!(a.bytes().all(|c| CROCKFORD.contains(&c)));
        assert_eq!(normalize("ab-c o il"), "ABC011");
    }
}
