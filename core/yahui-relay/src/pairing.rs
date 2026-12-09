//! The pairing rendezvous (docs/02-gateway/02.08-relay.md "Pairing through
//! the relay"): a one-time meeting point on the relay for a device that has
//! scanned a pairing code but cannot reach the Mac directly.
//!
//! Everything here is derived from the one-time pairing code, which only
//! the QR code (and the hub, as a hash) carries; the relay never learns the
//! code:
//!
//! - the **dial token** `T` = base64url(HKDF-SHA256(salt
//!   [`HKDF_SALT`], ikm = the normalized code, info [`HKDF_INFO_TOKEN`],
//!   32 bytes)), 43 characters. Only the device sends it, once, when it
//!   dials; whoever holds it saw the code.
//! - the **rendezvous id** `P` = hex of the first 16 bytes of
//!   SHA-256([`ID_PREFIX`] ‖ `T`), 32 hex characters like any relay id. The
//!   hub listens under `P`; the relay computes `P` from the token a device
//!   presents, so finding the listener needs the token (a preimage of `P`).
//! - the **ticket** `K` = base64url of the first 16 bytes of
//!   HMAC-SHA256(key = the hub's relay credential hash (32 bytes),
//!   [`TICKET_PREFIX`] ‖ `P` ‖ `:` ‖ `E`), 22 characters, where `E` is the
//!   code's expiry (Unix seconds). It is in the QR code next to the relay
//!   URL: it lets a relay check a device's dial **without any state** (the
//!   Worker refuses a dial with a wrong ticket before its Durable Object is
//!   touched) and tells it which user's listener the dial is for. It is
//!   short-lived (bound to `E`) and reveals nothing about the credential.
//!
//! A device dials `/v1/connect?to=P` with `Authorization: Pairing T.K.E`
//! (no relay credential); the hub listens with its credential on
//! `/v1/listen?id=P&pair=E`.

use sha2::{Digest, Sha256};

/// HKDF salt of the dial token.
pub const HKDF_SALT: &str = "yahui-pair-rendezvous-v1";
/// HKDF info of the dial token.
pub const HKDF_INFO_TOKEN: &str = "dial-token";
/// Prefix of the rendezvous id's hash input.
pub const ID_PREFIX: &str = "yahui-pair-id-v1:";
/// Prefix of the ticket's HMAC input.
pub const TICKET_PREFIX: &str = "yahui-pair-ticket-v1:";
/// The `Authorization` scheme of a pairing dial.
pub const SCHEME: &str = "Pairing ";

/// A pairing listener lives at most this long (a code's lifetime is five
/// minutes by default); a relay refuses a later expiry.
pub const MAX_SECS: u64 = 15 * 60;
/// Clock difference between a hub and a relay that is tolerated on top of
/// [`MAX_SECS`] (the expiry is the hub's clock).
pub const CLOCK_SLACK_SECS: u64 = 5 * 60;
/// Pairing listeners one relay user may have at once.
pub const MAX_LISTENERS_PER_USER: usize = 2;
/// Pairing dials per client address and minute (self-hosted relay; every
/// pairing dial counts, right or wrong) before `429`.
pub const DIALS_PER_MINUTE: u32 = 10;

/// Codes are compared without case, spaces or dashes, with the letters
/// Crockford base32 never uses read as the digits they look like (the hub's
/// own rule, so the device and the hub derive the same values).
pub fn normalize_code(code: &str) -> String {
    code.chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .map(|c| match c.to_ascii_uppercase() {
            'O' => '0',
            'I' | 'L' => '1',
            c => c,
        })
        .collect()
}

/// HMAC-SHA256 (RFC 2104).
pub fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    const B: usize = 64;
    let mut k = [0u8; B];
    if key.len() > B {
        k[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    inner.update(k.map(|b| b ^ 0x36));
    inner.update(msg);
    let ih = inner.finalize();
    let mut outer = Sha256::new();
    outer.update(k.map(|b| b ^ 0x5c));
    outer.update(ih);
    outer.finalize().into()
}

/// HKDF-SHA256 (RFC 5869) for one block of output (32 bytes).
fn hkdf32(salt: &[u8], ikm: &[u8], info: &[u8]) -> [u8; 32] {
    let prk = hmac_sha256(salt, ikm);
    let mut m = info.to_vec();
    m.push(1);
    hmac_sha256(&prk, &m)
}

/// base64url without padding.
pub fn b64url(b: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(b.len() * 4 / 3 + 2);
    for c in b.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        let chars = c.len() + 1;
        for i in 0..chars {
            out.push(A[((n >> (18 - 6 * i)) & 63) as usize] as char);
        }
    }
    out
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// The device's dial token for a pairing code (43 characters).
pub fn dial_token(code: &str) -> String {
    let t = hkdf32(
        HKDF_SALT.as_bytes(),
        normalize_code(code).as_bytes(),
        HKDF_INFO_TOKEN.as_bytes(),
    );
    b64url(&t)
}

/// The rendezvous id a dial token leads to (32 hex characters).
pub fn rendezvous_id(token: &str) -> String {
    let mut h = Sha256::new();
    h.update(ID_PREFIX.as_bytes());
    h.update(token.as_bytes());
    hex(&h.finalize()[..16])
}

/// The relay ticket for rendezvous `id` until `expires` (Unix seconds),
/// keyed with the hub's relay credential hash (22 characters).
pub fn ticket(credential_sha256: &[u8; 32], id: &str, expires: u64) -> String {
    let msg = format!("{TICKET_PREFIX}{id}:{expires}");
    b64url(&hmac_sha256(credential_sha256, msg.as_bytes())[..16])
}

/// [`ticket`] with the credential hash in hex (what a hub knows as
/// [`crate::token_sha256`] of its credential).
pub fn ticket_for_token(credential: &str, id: &str, expires: u64) -> String {
    let h: [u8; 32] = Sha256::digest(credential.as_bytes()).into();
    ticket(&h, id, expires)
}

/// What a device presents: `Pairing <token>.<ticket>.<expires>`.
pub fn authorization(token: &str, ticket: &str, expires: u64) -> String {
    format!("{SCHEME}{token}.{ticket}.{expires}")
}

/// A pairing dial's presented values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Presented {
    pub token: String,
    pub ticket: String,
    pub expires: u64,
}

/// Parses an `Authorization` header of a pairing dial (bounded: nothing
/// arbitrary is hashed).
pub fn parse_authorization(h: &str) -> Option<Presented> {
    let rest = h.strip_prefix(SCHEME)?.trim();
    if rest.len() > 120 {
        return None;
    }
    let mut it = rest.split('.');
    let (t, k, e) = (it.next()?, it.next()?, it.next()?);
    if it.next().is_some() {
        return None;
    }
    let b64 = |s: &str, n: usize| {
        s.len() == n
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    };
    if !b64(t, 43) || !b64(k, 22) || e.is_empty() || e.len() > 12 {
        return None;
    }
    if !e.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(Presented {
        token: t.to_owned(),
        ticket: k.to_owned(),
        expires: e.parse().ok()?,
    })
}

/// Whether an expiry is acceptable now: in the future, and not further
/// than [`MAX_SECS`] (plus [`CLOCK_SLACK_SECS`]).
pub fn expiry_ok(expires: u64, now_unix: u64) -> bool {
    expires > now_unix && expires <= now_unix + MAX_SECS + CLOCK_SLACK_SECS
}

/// Compares two strings in time independent of their contents (equal
/// lengths assumed; different lengths are unequal).
pub fn ct_eq_str(a: &str, b: &str) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let d = a
        .bytes()
        .zip(b.bytes())
        .fold(0u8, |acc, (x, y)| acc | (x ^ y));
    std::hint::black_box(d) == 0
}

/// Seconds since the Unix epoch.
pub fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fixed values the Worker's test (`relay/cloudflare/test/relay.test.js`)
    /// computes too: both sides must agree byte for byte.
    pub const VECTOR_CODE: &str = "TESTCODE0000000000000000AB";
    pub const VECTOR_HASH: &str =
        "3f1a3f1a3f1a3f1a3f1a3f1a3f1a3f1a3f1a3f1a3f1a3f1a3f1a3f1a3f1a3f1a";
    pub const VECTOR_EXPIRES: u64 = 1_900_000_000;

    #[test]
    fn hmac_matches_rfc_4231() {
        // Test case 2.
        let m = hmac_sha256(b"Jefe", b"what do ya want for nothing?");
        assert_eq!(
            hex(&m),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn hkdf_matches_rfc_5869() {
        // Test case 1 (first 32 bytes of the 42).
        let ikm = [0x0bu8; 22];
        let salt: Vec<u8> = (0u8..=0x0c).collect();
        let info: Vec<u8> = (0xf0u8..=0xf9).collect();
        assert_eq!(
            hex(&hkdf32(&salt, &ikm, &info)),
            "3cb25f25faacd57a90434f64d0362f2a2d2d0a90cf1a5a4c5db02d56ecc4c5bf"
        );
    }

    #[test]
    fn base64url() {
        assert_eq!(b64url(b""), "");
        assert_eq!(b64url(b"f"), "Zg");
        assert_eq!(b64url(b"fo"), "Zm8");
        assert_eq!(b64url(b"foo"), "Zm9v");
        assert_eq!(b64url(&[0xfb, 0xff]), "-_8");
    }

    #[test]
    fn derivations_are_stable_and_bounded() {
        let t = dial_token(VECTOR_CODE);
        assert_eq!(t.len(), 43);
        // Read the way the hub reads codes.
        assert_eq!(dial_token("testcode-0000 0000 0000 0000 ab"), t);
        assert_eq!(
            dial_token("TESTC0DE0000000000000000AB"),
            dial_token("TESTCODE0000000000000000AB")
        );
        let id = rendezvous_id(&t);
        assert!(crate::client::is_relay_id(&id), "{id}");
        let mut h = [0u8; 32];
        for (i, c) in VECTOR_HASH.as_bytes().chunks(2).enumerate() {
            h[i] = u8::from_str_radix(std::str::from_utf8(c).unwrap(), 16).unwrap();
        }
        let k = ticket(&h, &id, VECTOR_EXPIRES);
        assert_eq!(k.len(), 22);
        // The values the Worker's test expects.
        assert_eq!(
            (t.as_str(), id.as_str(), k.as_str()),
            (VECTOR_TOKEN, VECTOR_ID, VECTOR_TICKET),
            "update relay.test.js and these constants together"
        );
        let a = authorization(&t, &k, VECTOR_EXPIRES);
        assert_eq!(
            parse_authorization(&a),
            Some(Presented {
                token: t.clone(),
                ticket: k.clone(),
                expires: VECTOR_EXPIRES
            })
        );
        // Another code: unrelated values.
        assert_ne!(dial_token("TESTCODE0000000000000000AC"), t);
        assert_ne!(ticket(&h, &id, VECTOR_EXPIRES + 1), k);
    }

    // Also checked against Python's hmac/hashlib (an independent HKDF and
    // HMAC) when they were written.
    pub const VECTOR_TOKEN: &str = "35uiAwl4oHA6opvC6fz6ndlFHByYJ1SYTlaxz3P0vok";
    pub const VECTOR_ID: &str = "ac8bca7cdfe064025687ab8a84afe1d9";
    pub const VECTOR_TICKET: &str = "64rpE9LUF_h-tQObisfDvw";

    #[test]
    fn malformed_headers_are_refused() {
        let t = "a".repeat(43);
        let k = "b".repeat(22);
        assert!(parse_authorization(&format!("Pairing {t}.{k}.123")).is_some());
        for bad in [
            format!("Bearer {t}.{k}.123"),
            format!("Pairing {t}.{k}"),
            format!("Pairing {t}.{k}.12a"),
            format!("Pairing {t}.{k}.123.4"),
            format!("Pairing {t}x.{k}.123"),
            format!("Pairing {t}.{k}.1234567890123"),
            format!("Pairing {}.{k}.123", "+".repeat(43)),
        ] {
            assert!(parse_authorization(&bad).is_none(), "{bad}");
        }
        assert!(expiry_ok(1000 + 300, 1000));
        assert!(!expiry_ok(1000, 1000));
        assert!(!expiry_ok(1000 + MAX_SECS + CLOCK_SLACK_SECS + 1, 1000));
    }
}
