//! Pairing this device with a hub from its QR code or pasted text
//! (docs/02-gateway/02.07 "Pairing", 02.08 "Pairing through the relay").
//!
//! 1. The text is parsed ([`PairingPayload::decode`]).
//! 2. A new key pair is made for this hub.
//! 3. Every address in the payload is raced ([`crate::conn::race_routes`]),
//!    with its `tailnet:` form when the device's tailnet node runs
//!    ([`crate::tailnet`]: a direct pairing as well), and, when the code
//!    names a relay, its one-time rendezvous after them (ranked like every
//!    relay route: after the direct ones): mutual TLS with the hub pinned
//!    by the payload's fingerprint. On the connection that wins, and only
//!    there, one `pairing.claim {code, name}` frame. Only the real hub can
//!    complete that handshake, so the code is never shown to anyone else,
//!    the relay included.
//! 4. A claim through the relay waits until the owner approves it on the Mac
//!    (the hub says so with `pairing.pending`; [`PairProgress`]).
//! 5. The result is the credential ([`Invite`]) to keep in the Keychain.

use crate::conn::{race_routes, Attempt, ConnectError, ConnectOptions, Duplex};

/// What the phone says when no address of a code without a relay answers:
/// pairing then needs a direct route.
pub const NOT_DIRECT: &str = "Pair while on the same network or Tailscale as your Mac.";
/// What the phone says when neither an address nor the relay of the code
/// answered.
pub const NOT_REACHABLE: &str =
    "The Mac could not be reached, directly or through the relay. Check that the code is still shown on the Mac.";
use crate::device::DeviceKey;
use crate::invite::Invite;
use serde_json::{json, Value};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use yahui_protocol::frame::{encode_frame, HEADER_LEN, MAX_FRAME_LEN};
use yahui_protocol::jsonrpc::RpcError;
use yahui_protocol::pairing::{
    ClaimParams, ClaimResult, PairingPayload, PAIRING_CLAIM, PAIRING_PENDING,
};
use yahui_protocol::ApiErrorCode;

/// Why pairing failed, in the terms the phone shows.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PairError {
    /// The text is not a Yahui pairing code (or is damaged).
    #[error("{0}")]
    NotPairing(String),
    #[error("this pairing code has expired")]
    Expired,
    /// Already used, withdrawn (the Mac's sheet closed) or unknown to the
    /// hub; through the relay also `declined` on the Mac or `timeout` (not
    /// approved in time).
    #[error("this pairing code is no longer valid ({0})")]
    Invalid(String),
    /// Nothing answered: another network, the Mac asleep, "Allow devices to
    /// connect" off, the relay rendezvous gone. Starts with [`NOT_DIRECT`]
    /// for a code without a relay, else with [`NOT_REACHABLE`].
    #[error("the hub is not reachable: {0}")]
    Unreachable(String),
    /// Something answered that is not the hub of the QR code.
    #[error("the computer that answered is not the one that showed this code")]
    WrongHub,
    #[error("pairing failed: {0}")]
    Other(String),
}

impl From<ConnectError> for PairError {
    fn from(e: ConnectError) -> Self {
        if e.is_identity_mismatch() {
            return PairError::WrongHub;
        }
        match e {
            ConnectError::Refused(r) => match r.api_error() {
                Some(a) if a.code == ApiErrorCode::PairingExpired => PairError::Expired,
                Some(a) if a.code == ApiErrorCode::PairingInvalid => PairError::Invalid(
                    a.details
                        .as_ref()
                        .and_then(|d| d.get("reason"))
                        .and_then(Value::as_str)
                        .unwrap_or("unknown")
                        .to_owned(),
                ),
                Some(a) => PairError::Other(a.message),
                None => PairError::Other(r.message),
            },
            ConnectError::Io(m) | ConnectError::Tls(m) => PairError::Unreachable(m),
            ConnectError::NoAddress => PairError::Unreachable("no address".into()),
            ConnectError::WrongGateway { .. } => PairError::WrongHub,
            ConnectError::Key(m) => PairError::Other(m),
            // No pairing code is open on the Mac any more.
            ConnectError::NotAccepted(_) => PairError::Invalid("cancelled".into()),
            ConnectError::Relay(r) => PairError::Unreachable(format!("relay: {r}")),
        }
    }
}

/// What a pairing reports while it runs (the phone's pairing screen).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PairProgress {
    /// The claim reached the Mac through the relay and waits for the
    /// owner's approval there ("Waiting for approval on your Mac"), at
    /// most this long.
    WaitingForApproval { timeout_secs: u64 },
}

/// Pairs with the hub of `text`; `name` is how the owner will see this
/// device, `kind` what it is (`iPhone`, `iPad`, `cli`).
pub async fn pair(
    text: &str,
    name: &str,
    kind: &str,
    opts: &ConnectOptions,
) -> Result<Invite, PairError> {
    pair_observed(text, name, kind, opts, |_| {}).await
}

/// [`pair`], telling `progress` what it waits for.
pub async fn pair_observed(
    text: &str,
    name: &str,
    kind: &str,
    opts: &ConnectOptions,
    progress: impl Fn(PairProgress) + Send + Sync,
) -> Result<Invite, PairError> {
    let payload = PairingPayload::decode(text).map_err(|e| PairError::NotPairing(e.to_string()))?;
    let key = DeviceKey::generate().map_err(|e| PairError::Other(e.0))?;
    pair_with_key_observed(&payload, &key, name, kind, opts, progress).await
}

/// [`pair`] with a given key (tests; a client that keeps one key for every hub).
pub async fn pair_with_key(
    payload: &PairingPayload,
    key: &DeviceKey,
    name: &str,
    kind: &str,
    opts: &ConnectOptions,
) -> Result<Invite, PairError> {
    pair_with_key_observed(payload, key, name, kind, opts, |_| {}).await
}

/// The first answer to a claim: the result, or "waiting for approval" with
/// the connection to read the result from later.
enum FirstAnswer {
    Done(ClaimResult),
    Waiting(Box<dyn Duplex>, u64),
}

/// How much longer than the hub's own approval timeout the device waits.
const APPROVAL_GRACE: Duration = Duration::from_secs(15);

/// [`pair_with_key`], telling `progress` what it waits for.
pub async fn pair_with_key_observed(
    payload: &PairingPayload,
    key: &DeviceKey,
    name: &str,
    kind: &str,
    opts: &ConnectOptions,
    progress: impl Fn(PairProgress) + Send + Sync,
) -> Result<Invite, PairError> {
    let claim = json!({"jsonrpc": "2.0", "id": "pair", "method": PAIRING_CLAIM,
        "params": ClaimParams { code: payload.code.clone(), name: name.to_owned(), kind: kind.to_owned() }});
    let claim = serde_json::to_vec(&claim).expect("serializes");
    // The direct addresses (and their `tailnet:` forms), then the relay
    // rendezvous (whose id derives from the code; the relay learns the dial
    // token only when we dial).
    let mut candidates = crate::tailnet::with_forms(&payload.addresses, opts.tailnet.as_ref());
    let with_relay = !payload.relay_url.is_empty();
    if with_relay {
        let token = yahui_relay::pairing::dial_token(&payload.code);
        candidates.push(yahui_relay::address(
            &payload.relay_url,
            &yahui_relay::pairing::rendezvous_id(&token),
        ));
    }
    let pin = payload.cert_sha256.clone();
    let key2 = key.clone();
    let (code, ticket, expires) = (
        payload.code.clone(),
        payload.relay_ticket.clone(),
        payload.expires_at_unix,
    );
    let opts2 = opts.clone();
    // One candidate's connection: dial and TLS, which checks the pinned
    // fingerprint.
    let connect = move |addr: String| -> Attempt<(Box<dyn Duplex>, String)> {
        let pin = pin.clone();
        let key = key2.clone();
        let (code, ticket) = (code.clone(), ticket.clone());
        let opts = opts2.clone();
        Box::pin(async move {
            let io: Box<dyn Duplex> = match yahui_relay::parse_address(&addr) {
                Some((url, _)) => Box::new(
                    yahui_relay::dial_pairing(url, &code, &ticket, expires, opts.relay_batching)
                        .await
                        .map_err(ConnectError::Relay)?,
                ),
                None => crate::conn::dial_direct(&addr, &opts).await?.0,
            };
            let tls = crate::conn::tls_over(io, &pin, &key).await?;
            Ok((Box::new(tls) as Box<dyn Duplex>, addr))
        })
    };
    // Only the connections race; the claim goes on the one that wins. Two
    // routes to the same hub (its LAN and tailnet addresses, an address and
    // its `tailnet:` form) must not both claim the code: the hub refuses
    // the second claim, and that refusal can arrive before the first one's
    // result. A pairing has no last link: plain addresses go first. A claim
    // lost on the way (no answer; not a refusal) goes to the next route.
    let mut left = candidates;
    let first = loop {
        let (io, addr) = match race_routes(
            &left,
            opts.stagger,
            opts.relay_delay,
            None,
            opts.timeout,
            &connect,
        )
        .await
        {
            Ok(won) => won,
            Err(e) => break Err(e),
        };
        let answer = tokio::time::timeout(opts.timeout, claim_first(io, &claim))
            .await
            .unwrap_or_else(|_| {
                Err(ConnectError::Io(format!(
                    "{}: no answer to the claim",
                    crate::tailnet::plain(&addr)
                )))
            });
        match answer {
            Err(e) if !e.is_final() && left.len() > 1 => left.retain(|a| *a != addr),
            answer => break answer,
        }
    };
    let unreachable = |e: PairError| match e {
        // Say where to be (no relay), or that nothing answered.
        PairError::Unreachable(m) if with_relay => {
            PairError::Unreachable(format!("{NOT_REACHABLE} ({m})"))
        }
        PairError::Unreachable(m) => PairError::Unreachable(format!("{NOT_DIRECT} ({m})")),
        e => e,
    };
    let result = match first.map_err(|e| unreachable(PairError::from(e)))? {
        FirstAnswer::Done(r) => r,
        FirstAnswer::Waiting(mut io, secs) => {
            progress(PairProgress::WaitingForApproval { timeout_secs: secs });
            let wait = Duration::from_secs(secs) + APPROVAL_GRACE;
            match tokio::time::timeout(wait, read_answer(&mut io)).await {
                Err(_) => return Err(PairError::Invalid("timeout".into())),
                Ok(Ok(Answer::Result(r))) => r,
                Ok(Ok(Answer::Pending(_))) => {
                    return Err(PairError::Other("unexpected second pending notice".into()))
                }
                Ok(Err(e)) => return Err(unreachable(PairError::from(e))),
            }
        }
    };
    if result.gateway_id != payload.gateway_id {
        return Err(PairError::WrongHub);
    }
    let mut addresses = result.addresses.clone();
    for a in &payload.addresses {
        if !addresses.contains(a) {
            addresses.push(a.clone());
        }
    }
    Ok(Invite {
        gateway_id: result.gateway_id,
        addresses,
        cert_sha256: payload.cert_sha256.to_ascii_lowercase(),
        device_id: result.device_id,
        device_key: key.to_base64(),
        permission: result.permission,
        hub_name: if result.hub_name.is_empty() {
            payload.hub_name.clone()
        } else {
            result.hub_name
        },
        manager: String::new(),
        relay: result.relay,
    })
}

/// Sends the claim and reads the first answer.
async fn claim_first(mut io: Box<dyn Duplex>, claim: &[u8]) -> Result<FirstAnswer, ConnectError> {
    let f = encode_frame(claim).map_err(|e| ConnectError::Io(e.to_string()))?;
    io.write_all(&f)
        .await
        .map_err(|e| ConnectError::Io(e.to_string()))?;
    io.flush()
        .await
        .map_err(|e| ConnectError::Io(e.to_string()))?;
    match read_answer(&mut io).await? {
        Answer::Result(r) => Ok(FirstAnswer::Done(r)),
        Answer::Pending(secs) => Ok(FirstAnswer::Waiting(io, secs)),
    }
}

enum Answer {
    Result(ClaimResult),
    /// `pairing.pending`: waiting on the owner's answer, at most this many seconds.
    Pending(u64),
}

/// Reads one frame of the hub's answer to a claim.
async fn read_answer<S>(io: &mut S) -> Result<Answer, ConnectError>
where
    S: AsyncRead + Unpin + ?Sized,
{
    let mut h = [0u8; HEADER_LEN];
    io.read_exact(&mut h)
        .await
        .map_err(ConnectError::from_read)?;
    let len = u32::from_be_bytes(h) as usize;
    if len > MAX_FRAME_LEN {
        return Err(ConnectError::Io("oversize frame".into()));
    }
    let mut b = vec![0u8; len];
    io.read_exact(&mut b)
        .await
        .map_err(|e| ConnectError::Io(e.to_string()))?;
    let v: Value = serde_json::from_slice(&b).map_err(|e| ConnectError::Io(e.to_string()))?;
    if v.get("method").and_then(Value::as_str) == Some(PAIRING_PENDING) {
        let secs = v["params"]["timeout_secs"].as_u64().unwrap_or(60).min(600);
        return Ok(Answer::Pending(secs));
    }
    if let Some(e) = v.get("error") {
        let e: RpcError = serde_json::from_value(e.clone())
            .map_err(|e| ConnectError::Io(format!("bad error object: {e}")))?;
        return Err(ConnectError::Refused(e));
    }
    serde_json::from_value(v["result"].clone())
        .map(Answer::Result)
        .map_err(|e| ConnectError::Io(format!("bad pairing result: {e}")))
}
