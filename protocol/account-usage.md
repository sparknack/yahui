# Account usage (`account_usage` protocol)

The subscription quota of the agents' accounts (Claude Code, Codex, Antigravity CLI, Grok Build), read on one machine the user chooses per agent by [tokscale](https://github.com/junhoyeo/tokscale), a third-party CLI (MIT) that the source downloads and runs. tokscale reads the logins the agents' own CLIs already hold on that machine (Codex's auth file, Claude Code's login in the keychain, agy's and Grok's logins); Yahui never opens a browser sign-in. Credentials stay on the machine; only the readings travel. Direction and trust: [00 › 账户用量](../docs/00-design-decisions.md#账户用量). Wire types: `core/yahui-protocol/src/account_usage.rs`.

## Overview

```mermaid
flowchart LR
    subgraph B["machine B (Claude Code, Codex, agy assigned)"]
      SB["source<br/>state/account-usage.json"] -->|runs| T["tokscale usage --json"]
      T -->|reads| L["the CLIs' own logins"]
    end
    subgraph C["machine C (Grok Build assigned)"]
      SC["source<br/>state/account-usage.json"]
    end
    subgraph A["machine A (nothing assigned)"]
      SA["source<br/>state/account-usage.json"]
    end
    APP["client"] -->|account_usage.watch / configure| SA
    APP --> SB
    APP --> SC
```

- **One settings document, a copy on every source.** `UsageSettings` says, per agent, which one machine reads it and how often, and which tokscale version every machine runs. Every source keeps a copy in its state store; the copy with the highest `revision` is the one in force. A client writes the whole document to every machine it reaches, and when a watch shows it a copy older than the newest it knows (a machine that was offline during a change), it writes the newest one there. Sources never talk to each other.
- **Each source carries out only its own assignments.** A source reads the agents whose assignment names its own `machine_id`, each at its own interval, and stops reading an agent as soon as a newer copy moves it elsewhere.
- **Why a copy everywhere.** The assignment must be known while the assigned machine is offline: the client then shows that machine as offline for the agent and never shows another machine's reading in its place. A copy only on the assigned machine would leave a client with no record of the assignment exactly when that machine is unreachable.
- **The source schedules, not the client.** Readings are taken whether or not a client is connected, so a client that connects sees a fresh reading at once and two devices never run tokscale twice for one interval. One run returns every provider tokscale knows, so a run that is due for one agent also answers for every assigned agent due within `COALESCE_S` (60 s); each agent still keeps its own interval.

## Protocol

A protocol of its own, `account_usage` version 1, negotiated in `session.hello` like `groups`. The hub lists it in its hello result when it knows it and reports it per machine in `machines.watch` `protocols` when that machine's source offers it. Every request carries a `machine_id` and is routed by it like `catalog.get`, through any route. The hub adds `caller.permission` as for every forwarded request.

| Capability | Devices |
| --- | --- |
| `account_usage.watch` | every device (read and control) |
| `account_usage.configure`, `account_usage.check` | control devices only |

The hub refuses the two write methods from a read device (`forbidden`); the source checks `caller.permission` again. Network Debug counts the traffic under `other`.

## Types

```jsonc
// UsageSettings
{"revision": "1796811000000", "tool_version": "4.25.0",
 "agents": [{"agent": "claude", "machine_id": "mach_b", "interval_s": 600},
            {"agent": "grok",   "machine_id": "mach_c", "interval_s": 1800}]}
```

- `revision`: made by the writing client: its clock's Unix time in milliseconds, at least one more than the highest revision it has seen. `"0"` is a copy never written. Compared as a number.
- `tool_version`: the tokscale version every source installs and runs. Absent: the version the source was built with (`ACCOUNT_USAGE_DEFAULT_TOOL_VERSION`, 4.25.0). Form `1.2.3` with an optional `-pre` or `+build` part, at most 64 bytes.
- `agents`: at most one assignment per agent kind, at most 16. An agent without one is not read anywhere. `interval_s`: 60 to 86400; a new assignment gets 600 (10 minutes).

Agent kinds: `claude` (Claude Code), `codex` (Codex), `agy` (Antigravity CLI), `grok` (Grok Build). `grok` is an agent kind only here: Yahui has no adapter for Grok Build. The source says which agents it can read, with their names (`AccountUsageState.agents`), so the client offers them without a list of its own.

```jsonc
// AccountUsageState: what one machine holds and does
{"settings": UsageSettings,
 "agents": [{"kind": "claude", "name": "Claude Code"}, …],
 "tool": {"state": "ready", "version": "4.25.0", "latest": "4.26.1", "checked_at": "2026-12-09T08:00:00Z"},
 "readings": [AgentUsageReading, …]}
```

- `settings`: this machine's copy.
- `tool`: this machine's tokscale. `state`: `absent` (never installed: no agent was ever assigned here), `installing` (downloading or checking the settings' version; an installed version keeps running meanwhile), `ready`, `failed` (`error`). `version`: installed now. `latest`: the registry's newest version as last read, `checked_at` when. `error`: `{code, message}`, `code` one of `unsupported_platform`, `proxy_failed`, `download_failed`, `integrity_mismatch`, `install_failed`, `run_failed`, `output_unreadable`; `message` in plain words.
- `readings`: one per assignment that names this machine, in the settings' order.

```jsonc
// AgentUsageReading
{"agent": "agy", "status": "ok",
 "attempted_at": "2026-12-09T08:10:00Z", "read_at": "2026-12-09T08:10:00Z",
 "accounts": [{"label": "first@example.com",
               "windows": [{"window": "five_hour", "used_percent": 70.0, "resets_at": "2026-12-09T09:30:00Z", "observed_at": "2026-12-09T08:10:00Z"}]},
              {"label": "second@example.com", "windows": […]}]}
```

- `status`: `waiting` (assigned, not read yet), `installing` (waiting for tokscale), `ok`, `signed_out` (tokscale found no account of the agent on the machine), `provider_error` (tokscale reported an error for the agent; `message` in its words), `tool_failed` (see `tool.error`). `offline` is never sent by a source: the client library sets it when no route reaches the assigned machine.
- `attempted_at`: when the last attempt ended. `read_at`: when `accounts` were read. A failed attempt keeps the accounts of the last one that read them, so `read_at` may be older than `attempted_at`.
- `accounts`: one per account (agy can be signed in to several). `label`: the account as the login names it (an e-mail address) when tokscale gives one; shown to the user, never used as a key. `plan`: the subscription. `windows`: `RateLimitWindow` as in session readings (`docs/03-agents/03.03` §7.2): `window` is `five_hour` or `seven_day` where the window is one of those, else tokscale's label (a model name for a per-model weekly window); `used_percent` 0 to 100; `resets_at`; `observed_at` the reading's time.

## Methods

| Method | Params | Result |
| --- | --- | --- |
| `account_usage.watch` | `{machine_id}` | `{watch_id, cache_epoch, seq: "0", state: AccountUsageState}`, then `watch.event` notifications until `watch.close` or `watch.closed` |
| `account_usage.configure` | `{machine_id, settings: UsageSettings}` | `{settings}`: the copy the source holds after the write |
| `account_usage.check` | `{machine_id}` | `{}` |

- **Notification.** `watch.event` with `type: "account_usage.changed"` and data the whole `AccountUsageState`, after every change (a reading, the tool's state, the settings). No partial updates. `cache_epoch` is the source's.
- **`configure`** keeps the written document when its `revision` is higher than the copy's, else keeps the copy (the answer then shows the newer copy); either way it is not an error. A document that fails `UsageSettings::validate` is refused `invalid_settings`. Repeating a write changes nothing, so a write whose result is unknown can be repeated; the client never repeats one by itself except to bring an older copy up to date.
- **`check`** reads the registry's latest version now, retries a failed install, and reads every agent assigned to the machine now (one run). What changed arrives in the watch.

## What the source does

- **Storage.** `state/account-usage.json` (`{settings}`, 0600, written atomically) in the state store: clearing the cache keeps it. Readings live in memory only; after a restart every assigned agent is `waiting` until its first run.
- **Install.** Only while an agent is assigned to the machine. The platform package of the settings' version: npm registry metadata of `@tokscale/cli-<os>-<arch>[-libc]` at that version (`darwin-arm64`, `darwin-x64`, `linux-arm64-musl`, `linux-x64-musl`; other platforms `unsupported_platform`), its `dist.tarball` (served by the registry's own host), checked against `dist.integrity` (SHA-512) before anything is written, the one binary (`package/bin/tokscale`) taken out of the tarball; the package's other files are not installed. Installed as one file in the state store, `tools/tokscale`, with `tools/tokscale.json` (`{version, integrity}`) beside it; each written to a fixed partial name and renamed over the old one, nothing deleted. A version already installed keeps running until the new one is in place, also when installing the new one failed. A failed install is tried again after 15 minutes, at once on `check` or when the settings name another version.
- **Latest.** `dist-tags.latest` of `@tokscale/cli`, read when installing, on `check`, and at most once a day while an agent is assigned to the machine.
- **Update.** The user's Update writes the settings with `tool_version` set to the latest; every source installs it when its copy changes.
- **Run.** `tokscale usage --json --no-spinner`, at most one at a time per machine, 60 s limit (`run_failed`). Each provider object of the output is matched to an agent: `Claude` → `claude`, `Codex` → `codex`, `Antigravity` → `agy` (one object per signed-in account), `Grok` → `grok`; other providers (`Amp`) and unknown keys are ignored. A provider object with `error` makes `provider_error`; an assigned agent with no object makes `signed_out`. Output that is not a JSON array is `output_unreadable`.
- **Proxy.** Every request for this (registry metadata, tarball) goes through the machine's system proxy, and the tokscale process gets it as `HTTPS_PROXY`, `HTTP_PROXY`, `ALL_PROXY` and `NO_PROXY` (each also in lower case). When a proxy is set and fails, the request fails (`proxy_failed`); nothing falls back to a direct connection. A proxy set only by an automatic configuration script is `proxy_failed` too (the source cannot evaluate it), and tokscale is then not run. The system proxy is macOS's network settings (`scutil --proxy`: the HTTPS proxy, else the HTTP proxy through `CONNECT`, else the SOCKS proxy; the exceptions list goes direct and becomes `NO_PROXY`), elsewhere the process environment.

## What the client shows

The client library watches every machine whose route speaks `account_usage` and projects, per agent it can be read for, the agent's kind and name, its assignment from the newest copy (also from its own cache of the newest copy, for a cold start), and the reading of the assigned machine: that machine's `AgentUsageReading`, or `offline` (keeping the last reading it saw from that machine) when no route reaches it. Never another machine's reading. After a change of machine the projection shows `waiting` until the new machine's reading arrives.

**One display for account usage.** The sidebar footer's usage meters (03.03 §7.2) take an agent kind with an assignment from this projection: one meter per account of the reading, labelled with the plan and the account's label in the popover, and the session readings (`info.rate_limits`) of that kind are not drawn. An agent kind without an assignment keeps the session readings as before (only Codex records them). So each agent kind has one source for its meter, never two.

Settings (Mac and iPad, Settings › Agents › Account Usage): per agent, the machine (Off or one machine; offered: the machines whose route speaks `account_usage`, the assigned one even when offline) and the interval; per machine, the installed tokscale version, its state or error; the latest version across machines with an Update button; Check Now (`account_usage.check` on every machine with an assignment).

## Reason codes (`ApiError.code`)

| Code | When | `retry` |
| --- | --- | --- |
| `invalid_settings` | `configure` with a document that fails validation | `never` |
| `forbidden` | a write from a read device | `never` |
| `runtime_offline` | the machine is not reachable through this hub | `safe` |
| `protocol_unavailable` | the hub or the machine's source does not speak `account_usage` | `never` |

## Field classes

How the clients use each wire field (AGENTS.md section 3). These types never reach the chat page, so they are not in `agent-field-claims.json`; Swift tests of the settings and the meter cover the display and control fields.

| Field | Class | Use |
| --- | --- | --- |
| `UsageSettings.revision` | control | the newest copy is in force; an older copy is brought up to date |
| `UsageSettings.tool_version` | display | Settings: the version in force |
| `UsageAssignment.agent` | control | matches readings and `agents` |
| `UsageAssignment.machine_id` | display | Settings: the machine picker; the meter's popover names the machine; control: whose reading is shown |
| `UsageAssignment.interval_s` | display | Settings: the interval |
| `UsageAgent.kind` | control | the agent's identity, its mark |
| `UsageAgent.name` | display | Settings rows, the meter's popover |
| `UsageTool.state` | display | Settings: per machine |
| `UsageTool.version` | display | Settings: installed version per machine |
| `UsageTool.latest` | display | Settings: latest version, offers Update when above `tool_version` |
| `UsageTool.checked_at` | display | Settings: "Checked …" |
| `ToolError.code` | control | picks the remedy text (proxy, platform) |
| `ToolError.message` | display | Settings and the meter's popover |
| `AgentUsageReading.agent` | control | which meter |
| `AgentUsageReading.status` | display | the meter's state (offline, signed out, error, waiting) |
| `AgentUsageReading.attempted_at` | display | popover: "Tried …" when it differs from `read_at` |
| `AgentUsageReading.read_at` | display | popover: "Updated …" |
| `AgentUsageReading.message` | display | popover: the provider's error |
| `UsageAccount.label` | display | popover: the account |
| `UsageAccount.plan` | display | popover: the plan |
| `UsageAccount.windows` (`window`, `used_percent`, `resets_at`, `observed_at`) | display | the meter's bars, as for session readings |
| `watch_id`, `cache_epoch`, `seq` | control | as for catalog watches |

## Example

```jsonc
→ {"jsonrpc":"2.0","id":"4","method":"account_usage.configure",
   "params":{"machine_id":"mach_a","settings":{"revision":"1796811000000","tool_version":"4.25.0",
   "agents":[{"agent":"claude","machine_id":"mach_b","interval_s":600}]}}}
← {"jsonrpc":"2.0","id":"4","result":{"settings":{"revision":"1796811000000","tool_version":"4.25.0",
   "agents":[{"agent":"claude","machine_id":"mach_b","interval_s":600}]}}}
← {"jsonrpc":"2.0","method":"watch.event","params":{"watch_id":"w9","cache_epoch":"c4","seq":"3",
   "type":"account_usage.changed","data":{"settings":{…},"agents":[…],
   "tool":{"state":"failed","error":{"code":"proxy_failed","message":"the system proxy refused the connection"}},
   "readings":[{"agent":"claude","status":"tool_failed","accounts":[]}]}}}
```

More examples: `core/yahui-protocol/tests/fixtures/account_usage.json`.

## Current Status

Protocol, source and hub are built: the settings store, install, proxy, run and schedule (`core/yahui-source/src/account_usage.rs`, `tokscale.rs`, `proxy.rs`), the hub's routing and permission check, `account_usage` in the supported protocol ranges. The client library is built too: the watch of every machine that speaks `account_usage`, the projection, bringing older copies up to date, the cache file, the writes and Check Now (`core/yahui-client/src/account_usage.rs`, `client.rs`), with the FFI (`core/yahui-ffi/src/account_usage.rs`) and the app's settings (Settings › Agents › Account Usage) and meters (`AccountUsage.swift`, `Usage.swift`). Not proven: the app's Swift code has not been compiled or run against these changes, and the settings and the meter have not been clicked through with a real source; the tokscale process itself (start, proxy environment, 60 s limit) and the download from the real registry run only on a machine with the source; the tests use a registry on the loopback and a fake tool.
