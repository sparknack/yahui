# Yahui relay on your own server

The relay lets your paired phone reach your Mac and machines when no direct route works (docs/02-gateway/02.08-relay.md). Instead of the Cloudflare Worker you can run it on a server of your own: `yahui-gateway relay serve`, the same static Linux binary Yahui installs on your ssh machines, behind Caddy for HTTPS. It speaks the Worker's protocol, so the Mac, your machines and your phone only need its URL.

It sees what the Worker sees: ciphertext (the end-to-end TLS between your devices and your hubs runs inside), sizes, timing and IP addresses. It stores nothing but the SHA-256 hashes of relay credentials.

**How to set it up:** follow `relay-setup.md`, section "3. Own server (operator)": it is next to this file in the kit the Mac writes (`~/Library/Application Support/Yahui/relay/selfhost`), and in the repository at `docs/guides/relay-setup.md`. The Mac's Settings › Remote Access › Set up a relay gives you a prompt for your coding agent (Claude Code, Codex, …), which follows that guide; you can also follow it by hand. The same guide covers rotation, upgrades, users, joining someone else's relay and removal. This README is the reference for what is in this folder.

## What is in this folder

| File | |
|---|---|
| `yahui-gateway` | the Linux relay binary for your server's architecture (from the Mac app) |
| `docker-compose.yml`, `Dockerfile`, `start.sh` | the relay (a tiny `scratch` image, non-root, read-only) and Caddy with automatic HTTPS; `./start.sh` starts or updates them |
| `Caddyfile` | HTTPS for `RELAY_DOMAIN`, `/v1/*` proxied with WebSockets, everything else a bare `404` |
| `relay.env` | `RELAY_DOMAIN` (the Mac fills it in), optional `CF_API_TOKEN` for the DNS-01 variant |
| `yahui-relay.service` | the systemd unit for running without Docker |
| `config/credentials` | the **users file**: only hashes, never a credential (0600) |
| `relay-setup.md` | the set-up guide |

## Users

One relay can serve several Macs and people; each is one line of `config/credentials`:

```
on  2026-12-02  3f1a…(64 hex)[,next hash while rotating]  Alice's Mac
off 2026-11-20  ab12…(64 hex)                             Old laptop
```

A user's listener ids are its own: another user's credential cannot reach or take them over. Disabling or removing a user closes its connections at once. Edit with the binary (never needs a credential; run on the host, the container mounts the folder read only):

```sh
G=yahui-relay/yahui-gateway; F=yahui-relay/config/credentials
$G relay users --file $F list [--server 127.0.0.1:8787]   # with live counts (systemd; Docker: docker compose exec relay /yahui-gateway relay users --file /config/credentials list --server 127.0.0.1:8787)
$G relay users --file $F add --label "Bob's Mac" --hash <hash Bob's Mac printed with relay join>
$G relay users --file $F disable|enable|remove "Bob's Mac"   # or 8+ hex digits of a hash
$G relay users --file $F set-hashes "Bob's Mac" --hash <new> [--hash <old>]
$G relay users --file $F put --label "…" --hash <new> [--hash <old>]   # what each Mac runs for its own entry
```

Edits are atomic (a new file renamed over the old one, same mode and owner); the relay applies them within two seconds (or at once on `docker compose kill -s HUP relay` / `systemctl reload yahui-relay`). A file of bare hashes (the earlier format) is one user. A file that does not parse is ignored and the previous users stay.

`--refusal-message "Ask ops@example.com for access"` (or `YAHUI_RELAY_REFUSAL_MESSAGE`) is shown by Yahui to a Mac whose credential is not accepted (yet); one line, at most 300 characters, readable by anyone.

## Options

`yahui-gateway relay serve --help` lists them; each also reads an environment variable (`YAHUI_RELAY_…`). Defaults:

| Option | Default | |
|---|---|---|
| `--listen` | `127.0.0.1:8787` | plain HTTP/WebSocket unless `--tls-cert` |
| `--credentials-file` | (required) | the users file; re-read on change and SIGHUP; refuses to start without an enabled user |
| `--refusal-message` | none | text for refused clients |
| `--tls-cert`, `--tls-key` | | HTTPS by the relay itself |
| `--trust-proxy` | off | client address from `X-Forwarded-For` (its last entry); only behind a proxy that sets it |
| `--max-connections` | 1024 | all TCP connections |
| `--max-handshakes-per-ip` | 128 | connections still in their handshake from one address (without `--trust-proxy`) |
| `--max-listeners` | 64 | hubs (each Mac, each machine) |
| `--max-sessions` / `--max-sessions-per-listener` | 256 / 64 | device sessions |
| `--buffer-bytes` | 1 MiB | queued towards one socket before its peer is held back |
| `--max-message-bytes` | 1 MiB | WebSocket message and frame size (clients send 64 KiB) |
| `--idle-timeout-secs` | 120 | no traffic either way (clients ping every 30 s) |
| `--handshake-timeout-secs` | 10 | TLS handshake and request head |
| `--accept-timeout-secs` | 20 | a session its hub does not accept |
| `--auth-failures-per-minute` | 20 | per address, then `429` |

Limits reached: `503` (the hub then shows "busy"; there is no quota here). Graceful shutdown on SIGTERM: sockets are closed with 1001 and clients reconnect.

Without any proxy the relay can serve HTTPS itself: `--listen [::]:443 --tls-cert fullchain.pem --tls-key privkey.pem` (the commented `ExecStart` in the unit, with `AmbientCapabilities=CAP_NET_BIND_SERVICE`). The certificate must be **publicly trusted** (e.g. from certbot or acme.sh): Yahui's clients trust the public web PKI only, a private CA is not supported.

## Logs

`docker compose logs -f relay` (or `journalctl -u yahui-relay -f`). The relay logs connections, sessions, refusals and revocations with client addresses and shortened ids and hashes; never a credential, a URL or a query. Caddy writes no access log unless you add a `log` directive.

## Hardening checklist

- DNS only (not proxied); ports 80 and 443 open, nothing else.
- Keep `config/credentials` 0600 (start.sh does).
- Keep the server patched (`unattended-upgrades`), ssh with keys only.
- Update the relay with the Mac app and Caddy (`docker compose pull caddy && ./start.sh`).
- Watch the logs for `credential refused` bursts; disable a user or rotate if a device was lost.

## Test on one computer

`test-local.sh` (this folder, in the repository) brings the stack up on localhost with Caddy's internal CA (no public IP, no real domain) and runs Yahui's relay tests through it.
