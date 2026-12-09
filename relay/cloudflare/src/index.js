// Yahui relay on Cloudflare Workers (docs/02-gateway/02.08-relay.md).
//
// The relay splices WebSocket byte streams between a device and a machine
// that cannot reach each other directly. It sees only the TLS records of
// the end-to-end channel that runs inside: no keys, no content, no history.
//
// Protocol 1 (every endpoint but /v1/version needs `Authorization: Bearer
// <relay credential>`; the Worker compares SHA-256 of it with the deployed
// RELAY_TOKEN_SHA256 list before any Durable Object is touched):
//   GET /v1/version            → {"relay":"yahui","protocol":1,"version":...}
//   GET /v1/check              → 204 (credential accepted) / 401
//   WS  /v1/listen?id=R        a machine's control socket (relay id R, random)
//   WS  /v1/connect?to=R       a device's session to machine R
//   WS  /v1/accept?id=R&s=S    the machine's side of session S
// Control messages are text JSON: to a listener {"t":"open","s":S} when a
// device connects; to both session sockets {"t":"ready"} once spliced.
// After "ready", binary messages are forwarded unchanged to the peer.
// Text "ping" is answered "pong" by the runtime without waking the object.
//
// Users (src/auth.js): a listener id belongs to the user whose credential
// registered it; another user's credential is answered as for an unknown id.
//
// One Durable Object instance holds every connection of the deployment,
// using the WebSocket Hibernation API: idle sockets do not keep it running.

// Pairing through the relay (src/auth.js "Pairing"): a hub opens a one-time
// rendezvous with `/v1/listen?id=P&pair=E` (with its credential; confirmed
// with {"t":"pairing","until":E}); a device reaches it once with
// `/v1/connect?to=P` and `Authorization: Pairing T.K.E` instead of a
// credential. The Worker checks the ticket against every user's hash
// before the object is touched; the object lets one session through to a
// live, unused rendezvous of that user and refuses everything else as for
// an unknown id. A user has at most PAIRING_MAX_PER_USER rendezvous.

import {
  identify,
  identifyPairing,
  live,
  pairingExpiryOk,
  sameUser,
  PAIRING_SCHEME,
} from "./auth.js";

const VERSION = "1.2.0";
const PROTOCOL = 1;
const ID_RE = /^[0-9a-f]{32}$/;
// The accepted hash the Worker matched, for the object (never the
// credential); whatever a client sends under this name is replaced.
const CRED_HEADER = "X-Yahui-Relay-Credential";
// A socket whose credential is no longer accepted (its user removed, its
// hash retired) is closed with this.
const CLOSE_REVOKED = 4001;
// The rendezvous a pairing dial was admitted for ("P:E"), for the object;
// set only by the Worker (a client's value is removed).
const PAIRING_HEADER = "X-Yahui-Pairing";
const PAIRING_MAX_PER_USER = 2;

export default {
  async fetch(request, env, ctx) {
    const url = new URL(request.url);
    if (url.pathname === "/v1/version") {
      return Response.json({ relay: "yahui", protocol: PROTOCOL, version: VERSION });
    }
    // Everything else needs the credential, or for a device dialling a
    // pairing rendezvous a ticket one of the users' hashes produces for it;
    // refused here, before the Durable Object (no DO request is spent on
    // strangers, nor on anyone without a pairing code's ticket).
    const pairingDial =
      url.pathname === "/v1/connect" &&
      (request.headers.get("Authorization") || "").startsWith(PAIRING_SCHEME);
    const pairing = pairingDial ? await identifyPairing(request, env, url.searchParams.get("to")) : null;
    const cred = pairingDial ? pairing && pairing.cred : await identify(request, env);
    if (!cred) {
      return new Response("unauthorized", { status: 401 });
    }
    if (url.pathname === "/v1/check") return new Response(null, { status: 204 });
    const kind = { "/v1/listen": "listen", "/v1/connect": "connect", "/v1/accept": "accept" }[url.pathname];
    if (!kind) return new Response("not found", { status: 404 });
    if (request.headers.get("Upgrade") !== "websocket") {
      return new Response("expected a WebSocket", { status: 426 });
    }
    const id = kind === "connect" ? url.searchParams.get("to") : url.searchParams.get("id");
    if (!id || !ID_RE.test(id)) return new Response("bad relay id", { status: 400 });
    // One object for the whole deployment: billed duration does not grow
    // with the number of machines.
    // The Worker's own class: `ctx.exports.Relay` (cf, cloudflare.config.ts
    // `exports`), else the `RELAY` binding (a Wrangler configuration).
    const ns = (ctx && ctx.exports && ctx.exports.Relay) || env.RELAY;
    const stub = ns.get(ns.idFromName("yahui"));
    const headers = new Headers(request.headers);
    headers.delete("Authorization");
    headers.set(CRED_HEADER, cred);
    headers.delete(PAIRING_HEADER);
    if (pairing) headers.set(PAIRING_HEADER, `${pairing.id}:${pairing.expires}`);
    try {
      return await stub.fetch(new Request(request, { headers }));
    } catch (e) {
      // Past the free plan's daily Durable Object limits, calls into the
      // object fail until the reset (00:00 UTC): clients show "over quota"
      // and retry slowly.
      return new Response("relay unavailable: " + String((e && e.message) || e), { status: 503 });
    }
  },
};

export class Relay {
  constructor(ctx, env) {
    this.ctx = ctx;
    this.env = env;
    // Heartbeats answered by the runtime: they never wake the object.
    ctx.setWebSocketAutoResponse(new WebSocketRequestResponsePair("ping", "pong"));
  }

  async fetch(request) {
    const url = new URL(request.url);
    const cred = request.headers.get(CRED_HEADER) || "";
    const credOf = (ws) => (ws.deserializeAttachment() || {}).c;
    const mine = (ws) => sameUser(this.env, credOf(ws), cred);
    const pair = new WebSocketPair();
    const [client, server] = Object.values(pair);
    const att = (ws) => ws.deserializeAttachment() || {};
    const now = Math.floor(Date.now() / 1000);
    if (url.pathname === "/v1/listen") {
      const id = url.searchParams.get("id");
      // A pairing rendezvous (`pair=E`, the code's expiry).
      const pairParam = url.searchParams.get("pair");
      let pair = null;
      if (pairParam !== null) {
        if (!/^[0-9]{1,12}$/.test(pairParam) || !pairingExpiryOk(Number(pairParam), now)) {
          return new Response("bad pairing", { status: 400 });
        }
        pair = Number(pairParam);
      }
      const olds = this.ctx.getWebSockets("l:" + id);
      // Another user's live listener stays untouched; the answer is that
      // of an id nobody listens on.
      if (olds.some((o) => !mine(o) && live(this.env, credOf(o)))) {
        return new Response("machine not listening", { status: 404 });
      }
      if (pair !== null) {
        // A rendezvous that had its one session is not opened again.
        if (olds.some((o) => att(o).pair && att(o).used)) {
          return new Response("machine not listening", { status: 404 });
        }
        // At most PAIRING_MAX_PER_USER live rendezvous per user; expired
        // ones found on the way are closed (no timers: hibernation).
        let count = 0;
        for (const o of this.ctx.getWebSockets("pl")) {
          const a = att(o);
          if (a.pair <= now) {
            try { o.close(1000, "pairing expired"); } catch {}
          } else if (mine(o) && !a.used && a.id !== id) {
            count++;
          }
        }
        if (count >= PAIRING_MAX_PER_USER) {
          return new Response("too many pairing listeners", { status: 429 });
        }
      }
      // A machine has one listener: a newer one replaces the older.
      for (const old of olds) {
        try { old.close(4000, "replaced"); } catch {}
      }
      if (pair !== null) {
        this.ctx.acceptWebSocket(server, ["l:" + id, "pl"]);
        server.serializeAttachment({ role: "l", id, c: cred, pair, used: false });
        server.send(JSON.stringify({ t: "pairing", until: pair }));
      } else {
        this.ctx.acceptWebSocket(server, ["l:" + id]);
        server.serializeAttachment({ role: "l", id, c: cred });
      }
    } else if (url.pathname === "/v1/connect") {
      const id = url.searchParams.get("to");
      // Set by the Worker for a pairing dial it admitted ("P:E").
      const pairing = request.headers.get(PAIRING_HEADER);
      // Only the user's own listener: another user's id reads as unknown.
      // A credential reaches ordinary listeners only; a pairing dial only
      // the live, unused rendezvous its ticket was made for, once.
      const listeners = this.ctx.getWebSockets("l:" + id).filter((l) => {
        if (!mine(l)) return false;
        const a = att(l);
        if (!pairing) return !a.pair;
        return `${a.id}:${a.pair}` === pairing && !a.used && a.pair > now;
      });
      if (listeners.length === 0) return new Response("machine not listening", { status: 404 });
      if (pairing) {
        listeners[0].serializeAttachment({ ...att(listeners[0]), used: true });
      }
      const s = randomHex(16);
      this.ctx.acceptWebSocket(server, ["d:" + s]);
      server.serializeAttachment({ role: "d", s, c: cred });
      listeners[0].send(JSON.stringify({ t: "open", s }));
    } else {
      const id = url.searchParams.get("id");
      const s = url.searchParams.get("s") || "";
      if (!ID_RE.test(s)) return new Response("bad session", { status: 400 });
      const device = this.ctx.getWebSockets("d:" + s).filter(mine);
      if (device.length === 0) return new Response("no such session", { status: 404 });
      this.ctx.acceptWebSocket(server, ["m:" + s]);
      server.serializeAttachment({ role: "m", s, id, c: cred });
      const ready = JSON.stringify({ t: "ready" });
      server.send(ready);
      device[0].send(ready);
    }
    return new Response(null, { status: 101, webSocket: client });
  }

  peer(ws) {
    const a = ws.deserializeAttachment() || {};
    if (a.role === "d") return this.ctx.getWebSockets("m:" + a.s)[0];
    if (a.role === "m") return this.ctx.getWebSockets("d:" + a.s)[0];
    return undefined;
  }

  async webSocketMessage(ws, message) {
    // Revoked (its hash left RELAY_TOKEN_SHA256): closed with its peer.
    // Heartbeats are answered by the runtime without waking the object, so
    // an idle socket is closed on its next real message or reconnect (a
    // self-hosted relay closes it at once).
    if (!live(this.env, (ws.deserializeAttachment() || {}).c)) {
      for (const w of [this.peer(ws), ws]) {
        if (w) {
          try { w.close(CLOSE_REVOKED, "credential not accepted"); } catch {}
        }
      }
      return;
    }
    if (typeof message === "string") return; // control from clients: none in protocol 1
    const p = this.peer(ws);
    if (p) {
      try { p.send(message); } catch { ws.close(1011, "peer gone"); }
    }
    // A device that sends before "ready" has no peer yet: dropped (clients wait).
  }

  async webSocketClose(ws, code, reason) {
    const p = this.peer(ws);
    if (p) {
      try { p.close(1000, "peer closed"); } catch {}
    }
    try { ws.close(1000, "closed"); } catch {}
  }

  async webSocketError(ws) {
    const p = this.peer(ws);
    if (p) {
      try { p.close(1011, "peer error"); } catch {}
    }
  }
}

function randomHex(n) {
  const b = new Uint8Array(n);
  crypto.getRandomValues(b);
  return [...b].map((x) => x.toString(16).padStart(2, "0")).join("");
}
