# Setting up a Yahui relay

Canonical copy: https://github.com/zhengbuqian/yahui/blob/master/docs/guides/relay-setup.md (a copy ships with the app next to the files it refers to).

This guide is written for an AI coding agent (Claude Code, Codex, …) that sets up a relay for the person it works for, and for a person reading along. The Yahui Mac app gives the agent a short prompt that names this file, a section, and what is known so far (URL, ssh target, folders). The same file ships next to the files it refers to (the kit folder `…/Yahui/relay/selfhost`, the Worker project `…/Yahui/relay/cloudflare`, and `…/Yahui/relay`), so it works offline and without a repository checkout.

A relay lets the person's phone reach their Macs and machines when no direct route works (away from home, no Tailscale). It forwards end-to-end encrypted bytes only. Background: `docs/02-gateway/02.08-relay.md` in the Yahui repository.

Contents: 1. Before you start · 2. Cloudflare Worker · 3. Own server (operator) · 4. Join someone else's relay (member) · 5. Rotate the credential · 6. Upgrade · 7. Users (operator) · 8. Remove the relay · 9. Troubleshooting

## 1. Before you start

### Rules for the agent (always)

- **Never print, log, paste or copy the relay credential.** It lives only in Yahui's folder on the Mac (`hub/relay.json`, `hub/relay-next.json`, mode 0600); do not open those files. Everything you need is the credential's **hash** (SHA-256), which Yahui already wrote into the hash file the prompt names. A hash admits nobody.
- **Never commit anything**, in any repository. Do not create files outside the folders this guide names (and `/tmp`).
- **Ask the person before** anything that costs money (a server, a domain, a paid plan), changes DNS, changes a firewall or opens ports, installs system packages on a server, or deletes something.
- **Use the person's existing ssh access** (`ssh user@host` must work without you typing a password). Never ask for, store or type passwords; if ssh asks for one, stop and tell the person to set up key login.
- **Cloudflare sign-in is done by the person** in their browser (`cf auth login` opens it). Never ask for an API token in chat.
- **Steps that need the person:** buying or choosing a domain, the DNS record, opening ports 80/443 at a cloud firewall, the Cloudflare login, and (for a member) the operator adding them. Tell the person exactly what to do, then wait and check.
- Run every Yahui command the way the prompt shows it: the full path of `yahui-gateway` and `--home '…'`. **In this guide, `relay …` is short for that full command** (`'<gateway>' relay … --home '<home>'`); only commands that start with `yahui-relay/yahui-gateway` run on the server. Each Yahui command prints JSON on one line; read fields from it. `"event":"error"` has `message` and `remedy`.
- After each step, run its check. If a check fails twice, read section 9 and tell the person what you see.

### What the person needs

| Route | Needs |
|---|---|
| Cloudflare Worker | A Cloudflare account (the free plan is enough), Node.js with npm on this Mac |
| Own server (operator) | A Linux server with a public IPv4 (or IPv6) address that the person reaches with `ssh user@host`; Docker with Compose (or systemd and Caddy); a domain name whose DNS they control; TCP ports 80 and 443 open to the internet |
| Join someone else's relay (member) | The relay's URL, and a way to send its operator a short text |

### Which route?

- **Cloudflare Worker:** nothing to run or patch, no server, no domain. A free daily quota (about 100,000 requests a day, plenty for one person); latency through Cloudflare's network. Cloudflare sees connection metadata.
- **Own server:** no quota, usually lower latency when the server is near the person, several people (users) on one server. Costs a small server and a domain, and the person keeps it patched.
- **Member:** someone else already runs a self-hosted relay and agrees to add this Mac.

If the person has not chosen, explain these three lines and ask.

### Yahui commands used in this guide

`relay show` (state, file paths and the exact server commands, never the credential), `relay prepare --kind selfhost --url URL --ssh SSH --arch ARCH` (rewrites the kit, e.g. for another architecture), `relay setup --url URL` (use the relay), `relay check` (is the credential accepted), `relay rotate [--finish]`, `relay remove`, `relay join --url URL` (member), `relay users …` (operator, run on the server with the kit's binary). `relay check` prints `"credential_accepted": true|false`, `"status"` (`accepted`, `not_accepted`, `not_accepted_yet` for a member) and, for a self-hosted relay, `"refusal_message"` (the operator's words, when set).

## 2. Cloudflare Worker

The Worker project is in the folder the prompt names (`…/Yahui/relay/cloudflare`); the secrets file holds only the hash (`…/Yahui/hub/relay-secrets.json`). Run everything in the project folder, with the pinned `cf` from `node_modules` (never a global `cf`, never `npx cf`: other tools are named `cf` too).

1. **Node.js:** `node --version` and `npm --version` must work (Node 20 or newer). If not, ask the person to install Node.js (nodejs.org or `brew install node`).
2. **Install the pinned tools:** `cd '<project folder>' && npm ci`. Check: `./node_modules/.bin/cf --version` prints `1.0.0-rc.…`.
3. **Sign in:** tell the person to run `cd '<project folder>' && ./node_modules/.bin/cf auth login` in their own terminal (a browser opens; they approve). Wait until they say the browser confirmed it. (The deploy in step 5 fails with an authentication error if not.)
4. **Dry run:** `./node_modules/.bin/cf deploy --dry-run --secrets-file '<secrets file>' </dev/null`. Check: it builds and lists the Worker `yahui-relay`, the `Relay` Durable Object and the secret `RELAY_TOKEN_SHA256` (value hidden); no errors.
5. **Deploy:** `CI=1 ./node_modules/.bin/cf deploy --secrets-file '<secrets file>' </dev/null` (without a terminal it applies without asking). Check: it prints the URL `https://yahui-relay.<account subdomain>.workers.dev`. If it asks to choose a workers.dev subdomain, tell the person to pick one in the Cloudflare dashboard (Workers & Pages) and run the deploy again.
6. **Connect the Mac:** `relay setup --url <the URL>`, then `relay check`. Done when `"credential_accepted": true`. Tell the person the URL.

Several users on one Worker: separate users by `;` in the secret (`aliceNew,aliceOld;bob`); each user's listener ids are its own. The Mac's own commands write a single user; editing the secret by hand for more is the operator's choice.

## 3. Own server (operator)

This Mac owns the server. The kit folder (`…/Yahui/relay/selfhost`) holds: `yahui-gateway` (the Linux relay binary for the server's architecture), `docker-compose.yml`, `Dockerfile`, `Caddyfile` (automatic HTTPS), `start.sh`, `yahui-relay.service` (systemd, without Docker), `relay.env` (the domain), `config/credentials` (the **users file**, only hashes, with this Mac's entry) and this guide. On the server the kit lives in `~/yahui-relay`. `relay show` prints the exact commands below with the names filled in (`copy_command`, `start_command`, `start_command_systemd`, `credentials_command`, `users_command`, `upgrade_command`, `logs_command`, `stop_command`); prefer them.

Write `SSH` for the ssh target and `DOMAIN` for the relay's domain below.

0. **Read the exact commands first:** run `relay show` and keep its `copy_command`, `start_command`, `start_command_systemd`, `credentials_command`, `users_command`, `upgrade_command`, `logs_command` and `stop_command`; the steps below name them. This Mac's entry in the users file is labelled with this Mac's name automatically (`label` in the output): there is no label to choose.
1. **Server reachable:** `ssh SSH true` works without a password. Check the architecture: `ssh SSH uname -m` (`x86_64`, or `aarch64`). If it differs from the prompt's, run `relay prepare --kind selfhost --url https://DOMAIN --ssh SSH --arch <arch>` (with the prompt's binary and `--home`) to put the right binary into the kit.
2. **Docker:** `ssh SSH 'docker compose version'`. If missing, ask the person before installing it (Debian/Ubuntu: Docker's official packages, `docker-ce` and `docker-compose-plugin`; the ssh user must be allowed to run `docker`). Without Docker, use the systemd variant (step 6b; Caddy installed on the host).
3. **DNS:** an `A` record (and `AAAA` if the server has IPv6) for `DOMAIN` pointing at the server's public address, **DNS only** (on Cloudflare: grey cloud, not proxied). Ask the person to create it (or do it with their DNS provider's tool if they ask you to and are signed in). Check: `dig +short DOMAIN` (or `host DOMAIN`) prints the server's address; `ssh SSH 'curl -s ifconfig.me'` shows which one that is.
4. **Ports:** TCP 80 and 443 open from the internet (80 is needed for the certificate, HTTP-01). Ask the person for a cloud firewall (provider's console); on the host: `ssh SSH 'sudo ufw status'` and, with permission, `sudo ufw allow 80,443/tcp`. Nothing else needs opening.
5. **Copy the kit (first install only):** check first: `ssh SSH 'test -e yahui-relay/config/credentials && echo exists'`.
   - Nothing there (no `~/yahui-relay` at all): `copy_command` (`scp -rp '<kit folder>' SSH:yahui-relay`, which creates `~/yahui-relay` with the kit's files directly in it; if a `~/yahui-relay` folder exists, scp would nest the kit inside it, so this is only for a server without one).
   - It exists (another Mac or person already uses this server): **do not copy the kit over it** (that would remove the other users). Compare `ssh SSH 'yahui-relay/yahui-gateway --version'` with `'<gateway>' --version` on this Mac (the kit's binary is of the same build): if they differ, run `upgrade_command`. Then add this Mac's entry: `credentials_command` (runs `yahui-relay/yahui-gateway relay users … put --label "…" --hash …` on the server; it changes only this Mac's entry).
   Check: `ssh SSH 'ls -l yahui-relay; yahui-relay/yahui-gateway relay users --file yahui-relay/config/credentials list'` shows this Mac's label.
6. **Start:**
   a. Docker: `ssh -t SSH 'cd yahui-relay && ./start.sh'` (`start_command`). Check: `ssh SSH 'cd yahui-relay && docker compose ps'` shows `relay` healthy and `caddy` up; `ssh SSH 'cd yahui-relay && docker compose logs --tail 50 caddy'` shows the certificate obtained for DOMAIN.
   b. systemd (no Docker): `start_command_systemd` installs and starts `yahui-relay.service` (needs sudo; ask first), then Caddy on the host with the kit's `Caddyfile` and `RELAY_UPSTREAM=127.0.0.1:8787`. Check: `ssh SSH 'systemctl status yahui-relay --no-pager'`.
7. **From outside:** `curl -s -o /dev/null -w '%{http_code}\n' https://DOMAIN/v1/check` prints `401` (the relay answers and wants a credential). `000` or a certificate error: section 9.
8. **Connect the Mac:** `relay setup --url https://DOMAIN`, then `relay check`. Done when `"credential_accepted": true`. Tell the person the URL `https://DOMAIN`.

Optional: a refusal message for people whose Mac is not (yet) accepted, e.g. where to ask for access. Docker: add `- --refusal-message=Ask ops@example.com for access` under `command:` in `docker-compose.yml` and run `./start.sh`; systemd: `Environment=YAHUI_RELAY_REFUSAL_MESSAGE=…` in the unit. One line, at most 300 characters, readable by anyone.

A second Mac of the same person: each Mac is its own user. Either the second Mac is also an operator with ssh access (its prompt leads here; step 5 finds the existing file and only adds its entry), or it joins as a member (section 4) and is added from the first Mac (section 7).

## 4. Join someone else's relay (member)

Someone else operates the relay; this Mac becomes one of its users. Nothing is installed anywhere.

1. `relay join --url <the relay's URL>`. It prints `send_to_operator`: a short text with this Mac's label and **hash** (never the credential) and the command the operator runs. Show the person that text and ask them to send it to the operator (mail, chat). Sending a hash is safe.
2. `relay check`: `"status":"not_accepted_yet"` until the operator added it (`refusal_message`, when present, is the operator's note on where to ask). Check again every minute or two (not more often); once `"credential_accepted": true` it sets the relay up by itself (`"set_up": true`). Done. Tell the person the relay is connected.
3. If the operator says they added it but the check still refuses: compare the hash they added with `relay show` → `hashes` (first 8 characters are enough), and that the URL is the same.

## 5. Rotate the credential

Do this after losing a device, or now and then. The relay accepts the old and the new credential side by side until everyone moved.

- Cloudflare: `relay rotate` (the secrets file now holds new and old), run the deploy of section 2 step 5, `relay rotate --finish` (checks the Worker accepts the new one, moves the Mac, its machines and devices), then the same deploy again (retires the old one).
- Own server (operator): `relay rotate`, run its `credentials_command` (puts new and old into this Mac's entry), `relay rotate --finish`, then the `credentials_command` that `--finish` printed (the new hash only). Live connections with the old credential are closed once it is retired; they reconnect with the new one.
- Member: `relay rotate` prints `send_to_operator` with both hashes; the person sends it; `relay rotate --finish` once the operator added it (it says `not_accepted` before); then send the new `send_to_operator` (new hash only) so the operator retires the old one.

Done when `relay rotate --finish` succeeded and `relay check` shows `"credential_accepted": true`.

## 6. Upgrade

After the Yahui app was updated: Cloudflare: `relay prepare` refreshes the project; run the deploy of section 2 step 5. Own server: `upgrade_command` (copies the kit's new `yahui-gateway` and runs `start.sh`; the users file stays). Check with `relay check` (`version`).

## 7. Users (operator)

On the server (paths relative to the ssh user's home; inside Docker the file is read only, so run these on the host with the kit's binary):

```
G=yahui-relay/yahui-gateway; F=yahui-relay/config/credentials
$G relay users --file $F list                       # label, short hashes, on/off, added
$G relay users --file $F add --label "Bob's Mac" --hash <64 hex>
$G relay users --file $F put --label "Bob's Mac" --hash <new> --hash <old>   # add or update the entry holding a hash
$G relay users --file $F set-hashes "Bob's Mac" --hash <new>
$G relay users --file $F disable "Bob's Mac"        # closes Bob's connections at once
$G relay users --file $F enable "Bob's Mac"
$G relay users --file $F remove 3f1a9b2c            # a label or 8+ hex digits of a hash
```

Live counts (listeners and sessions per user) from the running relay: Docker: `cd yahui-relay && docker compose exec relay /yahui-gateway relay users --file /config/credentials list --server 127.0.0.1:8787`; systemd: `$G relay users --file $F list --server 127.0.0.1:8787`. Labels are for the operator only; clients never see them. Each edit rewrites the file atomically and the relay applies it within two seconds. If `start.sh` changed the file's owner (a server where the kit belonged to root), run the commands with `sudo`.

The file is plain text, one user per line, `on|off  YYYY-MM-DD  hash[,next hash]  label`; it can also be edited by hand (a line that does not parse makes the relay keep its previous users and log a warning).

## 8. Remove the relay

- On the Mac: `relay remove` (the Mac, its machines and devices stop using the relay). Ask the person first.
- Cloudflare: optionally `./node_modules/.bin/cf workers delete yahui-relay` in the project folder (ask first; `--dry-run` previews).
- Own server: `relay remove` only forgets the relay on this Mac. Stop the server with `stop_command` (Docker) or `stop_command_systemd` if nobody else uses it (check `users_command` first); delete `~/yahui-relay` only when the person says so. If others still use it, remove only this Mac's entry: `$G relay users --file $F remove "<this Mac's label>"`.
- Member: `relay remove`, then ask the person to tell the operator to remove their entry (the `reminder` names label and hash).

## 9. Troubleshooting

| Symptom | Likely cause and fix |
|---|---|
| `relay check` fails with a connection error, `curl` prints `000` | DNS not pointing at the server yet (`dig +short DOMAIN`), ports 80/443 closed (cloud firewall, `ufw`), or the stack is not running (`docker compose ps`, `logs_command`). |
| Certificate errors, Caddy logs `challenge failed` or `timeout` | Port 80 closed or the record is proxied (orange cloud): use DNS only; or DNS-01 (see the Caddyfile comment, needs a DNS API token the person provides). Let's Encrypt rate limits: wait an hour, do not retry in a loop. |
| `curl https://DOMAIN/v1/check` gives `404` | The request did not reach the relay through Caddy: wrong domain in `relay.env`, or another web server on 443. |
| `credential_accepted: false`, status `not_accepted` (operator) | The server's users file lacks this Mac's current hash: run `credentials_command` again (it is safe to repeat); `users_command` lists the entries; compare with `relay show` `credential_sha256`. |
| `not_accepted_yet` (member) | The operator has not added the hash yet (or added another one): section 4 step 3. Do not retry more than every minute. |
| `401` versus `404` from the relay | `401` (`unauthorized`): the credential is not accepted. `404 machine not listening`: the credential is fine, but the machine is not connected to this relay (or belongs to another user). |
| Connected, then dropped every few minutes | A proxy or load balancer cutting WebSockets: no Cloudflare proxy in front (DNS only), Caddy from the kit (it keeps WebSockets), nothing else in between. |
| State `over_quota` / "busy" | Cloudflare: the free daily quota is used up until 00:00 UTC. Own server: its limits or rate limit answered (see `logs_command`). |
| `relay serve` does not start: `no enabled user` | The users file has no enabled user with a hash: add this Mac's entry (`credentials_command`). |

When stuck, show the person the last command, its output (it never contains the credential) and what you checked.
