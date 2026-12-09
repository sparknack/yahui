// The Worker's users and binding (docs/02-gateway/02.08-relay.md "Several
// users") and pairing through the relay ("Pairing through the relay"), run
// with Node's own test runner against a small fake of the Workers runtime
// (no Cloudflare, no workerd, no dependencies):
//
//   cd relay/cloudflare && node --test
//
// The protocol itself is exercised against workerd by test-local.sh.

import test from "node:test";
import assert from "node:assert/strict";
import {
  users,
  identify,
  live,
  sameUser,
  rendezvousId,
  pairingTicket,
} from "../src/auth.js";

// --- a fake runtime: WebSocketPair, hibernatable sockets, Response(101).
class FakeSocket {
  constructor() {
    this.sent = [];
    this.closed = null;
    this.att = null;
  }
  send(m) {
    if (this.closed) throw new Error("closed");
    this.sent.push(m);
  }
  close(code, reason) {
    if (!this.closed) this.closed = { code, reason };
  }
  serializeAttachment(a) {
    this.att = JSON.parse(JSON.stringify(a));
  }
  deserializeAttachment() {
    return this.att;
  }
}
globalThis.WebSocketPair = class {
  constructor() {
    this[0] = new FakeSocket();
    this[1] = new FakeSocket();
  }
};
globalThis.WebSocketRequestResponsePair = class {};
class FakeResponse {
  constructor(body, init = {}) {
    this.body = body;
    this.status = init.status ?? 200;
    this.webSocket = init.webSocket;
  }
  static json(v) {
    return new FakeResponse(JSON.stringify(v), { status: 200 });
  }
}
globalThis.Response = FakeResponse;

const { default: worker, Relay } = await import("../src/index.js");

function fakeCtx() {
  const sockets = [];
  return {
    sockets,
    setWebSocketAutoResponse() {},
    acceptWebSocket(ws, tags) {
      ws.tags = tags;
      sockets.push(ws);
    },
    getWebSockets(tag) {
      return sockets.filter((s) => !s.closed && s.tags.includes(tag));
    },
  };
}

async function sha(t) {
  const d = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(t));
  return [...new Uint8Array(d)].map((b) => b.toString(16).padStart(2, "0")).join("");
}

function token() {
  const b = new Uint8Array(32);
  crypto.getRandomValues(b);
  return Buffer.from(b).toString("base64url");
}

function hex(n) {
  const b = new Uint8Array(n);
  crypto.getRandomValues(b);
  return Buffer.from(b).toString("hex");
}

async function world(secretOf) {
  const [a, a2, b] = [token(), token(), token()];
  const h = { a: await sha(a), a2: await sha(a2), b: await sha(b) };
  const env = { RELAY_TOKEN_SHA256: secretOf(h) };
  const ctx = fakeCtx();
  const relay = new Relay(ctx, env);
  // Requests that reached the Durable Object (each one is billed).
  const doCalls = { n: 0 };
  const wctx = {
    exports: {
      Relay: {
        idFromName: () => "yahui",
        get: () => ({
          fetch: (r) => {
            doCalls.n++;
            return relay.fetch(r);
          },
        }),
      },
    },
  };
  const send = (path, auth, extra = {}) =>
    worker.fetch(
      new Request("https://relay.example.com" + path, {
        headers: { Authorization: auth, Upgrade: "websocket", ...extra },
      }),
      env,
      wctx,
    );
  const call = (path, tok, extra = {}) => send(path, "Bearer " + tok, extra);
  // The server side of the socket a 101 answer accepted (the newest).
  const last = () => ctx.sockets[ctx.sockets.length - 1];
  return { a, a2, b, h, env, ctx, relay, call, send, last, doCalls };
}

test("users: ';' separates users, ',' a user's hashes", async () => {
  const w = await world((h) => `${h.a},${h.a2};${h.b}`);
  assert.deepEqual(users(w.env), [[w.h.a, w.h.a2], [w.h.b]]);
  assert.equal(sameUser(w.env, w.h.a, w.h.a2), true);
  assert.equal(sameUser(w.env, w.h.a, w.h.b), false);
  assert.equal(live(w.env, w.h.b), true);
  const req = (t) => new Request("https://x/v1/check", { headers: { Authorization: "Bearer " + t } });
  assert.equal(await identify(req(w.b), w.env), w.h.b);
  assert.equal(await identify(req(token()), w.env), null);
  assert.equal(await identify(req("short"), w.env), null);
  // The single-user list of before ("new,old") is one user.
  assert.deepEqual(users({ RELAY_TOKEN_SHA256: `${w.h.a},${w.h.b}` }), [[w.h.a, w.h.b]]);
});

test("another user's id reads as unknown and cannot be taken over", async () => {
  const w = await world((h) => `${h.a},${h.a2};${h.b}`);
  const id = hex(16);
  assert.equal((await w.call(`/v1/listen?id=${id}`, w.a)).status, 101);
  const alice = w.last();
  // Bob dials Alice's id: the answer of an id nobody listens on.
  const theirs = await w.call(`/v1/connect?to=${id}`, w.b);
  const nobody = await w.call(`/v1/connect?to=${hex(16)}`, w.b);
  assert.deepEqual([theirs.status, theirs.body], [404, "machine not listening"]);
  assert.deepEqual([theirs.status, theirs.body], [nobody.status, nobody.body]);
  // Bob cannot replace Alice's listener; it stays open.
  assert.equal((await w.call(`/v1/listen?id=${id}`, w.b)).status, 404);
  assert.equal(alice.closed, null);
  // Nor by naming Alice's hash in the object's header: the Worker sets it.
  assert.equal(
    (await w.call(`/v1/connect?to=${id}`, w.b, { "X-Yahui-Relay-Credential": w.h.a })).status,
    404,
  );
  // Alice's other credential (rotation) is Alice's.
  assert.equal((await w.call(`/v1/connect?to=${id}`, w.a2)).status, 101);
  const device = w.last();
  const s = JSON.parse(alice.sent.at(-1)).s;
  const bobAccept = await w.call(`/v1/accept?id=${id}&s=${s}`, w.b);
  assert.deepEqual([bobAccept.status, bobAccept.body], [404, "no such session"]);
  assert.equal((await w.call(`/v1/accept?id=${id}&s=${s}`, w.a)).status, 101);
  assert.equal(device.sent.at(-1), JSON.stringify({ t: "ready" }));
  // Alice reconnects: hers is replaced (4000).
  assert.equal((await w.call(`/v1/listen?id=${id}`, w.a2)).status, 101);
  assert.equal(alice.closed.code, 4000);
});

test("a revoked user's sockets are closed (4001) on their next message", async () => {
  const w = await world((h) => `${h.a};${h.b}`);
  const id = hex(16);
  await w.call(`/v1/listen?id=${id}`, w.b);
  const listener = w.last();
  await w.call(`/v1/connect?to=${id}`, w.b);
  const device = w.last();
  const s = JSON.parse(listener.sent.at(-1)).s;
  await w.call(`/v1/accept?id=${id}&s=${s}`, w.b);
  const machine = w.last();
  await w.relay.webSocketMessage(device, new Uint8Array([1]).buffer);
  assert.equal(machine.sent.length, 2, "ready, then the bytes");
  // Bob removed from the secret.
  w.env.RELAY_TOKEN_SHA256 = w.h.a;
  await w.relay.webSocketMessage(device, new Uint8Array([2]).buffer);
  assert.deepEqual(device.closed, { code: 4001, reason: "credential not accepted" });
  assert.deepEqual(machine.closed, { code: 4001, reason: "credential not accepted" });
  assert.equal(machine.sent.length, 2, "nothing forwarded");
  // And refused from then on.
  assert.equal((await w.call(`/v1/listen?id=${id}`, w.b)).status, 401);
  // A revoked user's listener may be taken by the next registration.
  assert.equal((await w.call(`/v1/listen?id=${id}`, w.a)).status, 101);
});

// --- Pairing through the relay.

// The values yahui-relay's `pairing` tests derive (both sides must agree).
const VECTOR = {
  token: "35uiAwl4oHA6opvC6fz6ndlFHByYJ1SYTlaxz3P0vok",
  id: "ac8bca7cdfe064025687ab8a84afe1d9",
  hash: "3f1a".repeat(16),
  expires: 1900000000,
  ticket: "64rpE9LUF_h-tQObisfDvw",
};

test("pairing derivations match the Rust side", async () => {
  assert.equal(await rendezvousId(VECTOR.token), VECTOR.id);
  assert.equal(await pairingTicket(VECTOR.hash, VECTOR.id, VECTOR.expires), VECTOR.ticket);
});

// A rendezvous as a hub opens it and a device dials it (any 43 base64url
// characters do as a dial token here: the relay only hashes it).
async function rendezvous(hashOf, tok = token(), expires = Math.floor(Date.now() / 1000) + 300) {
  const id = await rendezvousId(tok);
  const ticket = await pairingTicket(hashOf, id, expires);
  return { tok, id, expires, ticket, auth: `Pairing ${tok}.${ticket}.${expires}` };
}

test("a pairing rendezvous takes exactly one device, without a credential", async () => {
  const w = await world((h) => `${h.a};${h.b}`);
  const r = await rendezvous(w.h.a);
  assert.equal((await w.call(`/v1/listen?id=${r.id}&pair=${r.expires}`, w.a)).status, 101);
  const hub = w.last();
  assert.deepEqual(JSON.parse(hub.sent.at(-1)), { t: "pairing", until: r.expires });
  // The device: no credential, the token and the ticket.
  assert.equal((await w.send(`/v1/connect?to=${r.id}`, r.auth)).status, 101);
  const device = w.last();
  const s = JSON.parse(hub.sent.at(-1)).s;
  // The hub accepts with its credential: spliced.
  assert.equal((await w.call(`/v1/accept?id=${r.id}&s=${s}`, w.a)).status, 101);
  const machine = w.last();
  assert.equal(device.sent.at(-1), JSON.stringify({ t: "ready" }));
  await w.relay.webSocketMessage(device, new Uint8Array([9]).buffer);
  assert.equal(machine.sent.length, 2, "ready, then the bytes");
  // Exactly once: a second device (the same code) is told nobody listens.
  const again = await w.send(`/v1/connect?to=${r.id}`, r.auth);
  assert.deepEqual([again.status, again.body], [404, "machine not listening"]);
  // A credential does not reach a rendezvous, even the owner's.
  assert.equal((await w.call(`/v1/connect?to=${r.id}`, w.a)).status, 404);
  // Nor is a used rendezvous opened again.
  assert.equal((await w.call(`/v1/listen?id=${r.id}&pair=${r.expires}`, w.a)).status, 404);
});

test("pairing dials without the code's ticket are strangers: 401, no Durable Object request", async () => {
  const w = await world((h) => `${h.a};${h.b}`);
  const r = await rendezvous(w.h.a);
  await w.call(`/v1/listen?id=${r.id}&pair=${r.expires}`, w.a);
  const hub = w.last();
  const sentBefore = hub.sent.length;
  const before = w.doCalls.n;
  const stranger = await w.send(`/v1/connect?to=${r.id}`, "Bearer " + token());
  const other = await rendezvous(w.h.a); // another code: another id
  const now = Math.floor(Date.now() / 1000);
  const bad = [
    // A wrong code: its token leads elsewhere; the ticket is not for it.
    [`/v1/connect?to=${other.id}`, `Pairing ${other.tok}.${r.ticket}.${r.expires}`],
    // The right token, a forged ticket.
    [`/v1/connect?to=${r.id}`, `Pairing ${r.tok}.${"A".repeat(22)}.${r.expires}`],
    // The right token and ticket, another expiry.
    [`/v1/connect?to=${r.id}`, `Pairing ${r.tok}.${r.ticket}.${r.expires + 1}`],
    // An id that is not the token's (an ordinary listener's, say).
    [`/v1/connect?to=${hex(16)}`, r.auth],
    // Expired, or too far ahead (a rendezvous lives at most 15 minutes).
    [`/v1/connect?to=${r.id}`, (await rendezvous(w.h.a, r.tok, now - 1)).auth],
    [`/v1/connect?to=${r.id}`, (await rendezvous(w.h.a, r.tok, now + 3600)).auth],
    // Malformed.
    [`/v1/connect?to=${r.id}`, `Pairing ${r.tok}.${r.ticket}`],
    // The pairing scheme anywhere else.
    [`/v1/listen?id=${r.id}`, r.auth],
    [`/v1/accept?id=${r.id}&s=${hex(16)}`, r.auth],
    [`/v1/check`, r.auth],
  ];
  for (const [path, auth] of bad) {
    const res = await w.send(path, auth);
    assert.deepEqual([res.status, res.body], [stranger.status, stranger.body], `${path} ${auth}`);
  }
  assert.deepEqual([stranger.status, stranger.body], [401, "unauthorized"]);
  assert.equal(w.doCalls.n, before, "no Durable Object request for any of them");
  assert.equal(hub.sent.length, sentBefore, "the hub heard nothing");
  // The right dial still works afterwards.
  assert.equal((await w.send(`/v1/connect?to=${r.id}`, r.auth)).status, 101);
});

test("pairing: users stay apart, client headers are replaced, at most two per user", async () => {
  const w = await world((h) => `${h.a};${h.b}`);
  const r = await rendezvous(w.h.a);
  await w.call(`/v1/listen?id=${r.id}&pair=${r.expires}`, w.a);
  const hub = w.last();
  // Bob's hash makes a valid ticket for Alice's rendezvous (an insider who
  // knows his own hash and Alice's code): admitted as Bob, then told
  // nobody listens; Alice's rendezvous stays usable.
  const bobs = await pairingTicket(w.h.b, r.id, r.expires);
  const res = await w.send(`/v1/connect?to=${r.id}`, `Pairing ${r.tok}.${bobs}.${r.expires}`);
  assert.deepEqual([res.status, res.body], [404, "machine not listening"]);
  assert.equal(hub.closed, null);
  // A credential with a forged pairing header is an ordinary dial.
  const forged = await w.call(`/v1/connect?to=${r.id}`, w.a, {
    "X-Yahui-Pairing": `${r.id}:${r.expires}`,
  });
  assert.equal(forged.status, 404);
  assert.equal((await w.send(`/v1/connect?to=${r.id}`, r.auth)).status, 101);
  // A bad expiry on listen.
  assert.equal((await w.call(`/v1/listen?id=${hex(16)}&pair=12x`, w.a)).status, 400);
  assert.equal((await w.call(`/v1/listen?id=${hex(16)}&pair=1`, w.a)).status, 400);
  // Two live rendezvous per user (the used one does not count).
  const e = Math.floor(Date.now() / 1000) + 300;
  assert.equal((await w.call(`/v1/listen?id=${hex(16)}&pair=${e}`, w.a)).status, 101);
  assert.equal((await w.call(`/v1/listen?id=${hex(16)}&pair=${e}`, w.a)).status, 101);
  const third = await w.call(`/v1/listen?id=${hex(16)}&pair=${e}`, w.a);
  assert.deepEqual([third.status, third.body], [429, "too many pairing listeners"]);
  // Bob's are his own count.
  assert.equal((await w.call(`/v1/listen?id=${hex(16)}&pair=${e}`, w.b)).status, 101);
  // Ordinary listeners are not limited by it.
  assert.equal((await w.call(`/v1/listen?id=${hex(16)}`, w.a)).status, 101);
});
