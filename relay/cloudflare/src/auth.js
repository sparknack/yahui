// The relay credential check and users (docs/02-gateway/02.08-relay.md
// "Access control", "Several users").
//
// RELAY_TOKEN_SHA256 holds the SHA-256 (hex) of every accepted credential:
// "new,old" while a rotation is under way (one user), and users separated
// by ";" ("aliceNew,aliceOld;bob"). A listener id belongs to the user whose
// credential registered it: another user's credential is answered as for
// an id nobody listens on.

async function sha256Hex(text) {
  const d = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text));
  return [...new Uint8Array(d)].map((b) => b.toString(16).padStart(2, "0")).join("");
}

function timingSafeEqualHex(a, b) {
  if (a.length !== b.length) return false;
  let r = 0;
  for (let i = 0; i < a.length; i++) r |= a.charCodeAt(i) ^ b.charCodeAt(i);
  return r === 0;
}

// The users: each a list of hashes.
export function users(env) {
  return String((env && env.RELAY_TOKEN_SHA256) || "")
    .split(";")
    .map((u) =>
      u
        .split(",")
        .map((s) => s.trim().toLowerCase())
        .filter((s) => /^[0-9a-f]{64}$/.test(s)),
    )
    .filter((u) => u.length > 0);
}

// The accepted hash the request's credential matches, else null: compared
// with every hash (no early exit).
export async function identify(request, env) {
  const h = request.headers.get("Authorization") || "";
  if (!h.startsWith("Bearer ")) return null;
  const token = h.slice(7).trim();
  if (token.length < 32 || token.length > 128) return null;
  const got = await sha256Hex(token);
  let ok = false;
  for (const u of users(env)) for (const a of u) ok = timingSafeEqualHex(a, got) || ok;
  return ok ? got : null;
}

// --- Pairing through the relay (docs/02-gateway/02.08-relay.md "Pairing
// through the relay"). A device that scanned a pairing code dials the
// hub's one-time rendezvous without a relay credential:
//   Authorization: Pairing <T>.<K>.<E>   on   /v1/connect?to=<P>
// T: the dial token (43 base64url characters, derived from the code; the
// relay never sees the code); P = hex(SHA-256("yahui-pair-id-v1:" + T))[0..32];
// E: the code's expiry (Unix seconds); K: the ticket, base64url of the first
// 16 bytes of HMAC-SHA256(key = a user's credential hash (32 bytes),
// "yahui-pair-ticket-v1:" + P + ":" + E). Checked here, without state: a
// dial whose ticket no user's hash produces never reaches the Durable Object.
export const PAIRING_SCHEME = "Pairing ";
// A rendezvous lives at most 15 minutes; 5 more for clock differences.
export const PAIRING_MAX_SECS = 15 * 60;
export const PAIRING_SLACK_SECS = 5 * 60;

function hexToBytes(h) {
  const b = new Uint8Array(h.length / 2);
  for (let i = 0; i < b.length; i++) b[i] = parseInt(h.slice(2 * i, 2 * i + 2), 16);
  return b;
}

function b64url(bytes) {
  let s = "";
  for (const x of bytes) s += String.fromCharCode(x);
  return btoa(s).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

// The rendezvous id a dial token leads to.
export async function rendezvousId(token) {
  const h = await sha256Hex("yahui-pair-id-v1:" + token);
  return h.slice(0, 32);
}

// The ticket a user's credential hash gives for rendezvous `id` until `expires`.
export async function pairingTicket(hashHex, id, expires) {
  const key = await crypto.subtle.importKey(
    "raw",
    hexToBytes(hashHex),
    { name: "HMAC", hash: "SHA-256" },
    false,
    ["sign"],
  );
  const mac = await crypto.subtle.sign(
    "HMAC",
    key,
    new TextEncoder().encode(`yahui-pair-ticket-v1:${id}:${expires}`),
  );
  return b64url(new Uint8Array(mac).slice(0, 16));
}

// Whether an expiry is acceptable now (ahead, and not too far).
export function pairingExpiryOk(expires, nowSecs) {
  return expires > nowSecs && expires <= nowSecs + PAIRING_MAX_SECS + PAIRING_SLACK_SECS;
}

// A pairing dial: { cred: the user hash whose ticket it is, id: P, expires: E },
// or null (then refused exactly like a wrong credential). `to` is the id
// the device dialled.
export async function identifyPairing(request, env, to) {
  const h = request.headers.get("Authorization") || "";
  if (!h.startsWith(PAIRING_SCHEME)) return null;
  const parts = h.slice(PAIRING_SCHEME.length).trim().split(".");
  if (parts.length !== 3) return null;
  const [token, ticket, e] = parts;
  const b64 = /^[A-Za-z0-9_-]+$/;
  if (token.length !== 43 || ticket.length !== 22 || !b64.test(token) || !b64.test(ticket)) return null;
  if (!/^[0-9]{1,12}$/.test(e)) return null;
  const expires = Number(e);
  if (!pairingExpiryOk(expires, Math.floor(Date.now() / 1000))) return null;
  const id = await rendezvousId(token);
  if (!timingSafeEqualHex(id, String(to || ""))) return null;
  let cred = null;
  // Every hash of every user, no early exit.
  for (const u of users(env)) {
    for (const a of u) {
      if (timingSafeEqualHex(await pairingTicket(a, id, expires), ticket)) cred = a;
    }
  }
  return cred ? { cred, id, expires } : null;
}

// Whether the hash is still accepted (revoked: closed on its next message).
export function live(env, h) {
  return !!h && users(env).some((u) => u.includes(h));
}

// Whether two hashes belong to one user (a rotating user's old and new).
export function sameUser(env, a, b) {
  return !!a && !!b && users(env).some((u) => u.includes(a) && u.includes(b));
}
