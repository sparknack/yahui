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
 "accounts": [{"windows": [
   {"window": "seven_day", "group": "gemini-models", "group_name": "Gemini Models", "period_s": 604800,
    "used_percent": 58.5, "resets_at": "2026-12-12T03:58:44Z", "observed_at": "2026-12-09T08:10:00Z"},
   {"window": "five_hour", "group": "gemini-models", "group_name": "Gemini Models", "period_s": 18000,
    "used_percent": 0.0, "observed_at": "2026-12-09T08:10:00Z"},
   {"window": "seven_day", "group": "claude-and-gpt-models", "group_name": "Claude and GPT models", "period_s": 604800,
    "used_percent": 10.1, "resets_at": "2026-12-14T00:00:00Z", "observed_at": "2026-12-09T08:10:00Z"},
   {"window": "five_hour", "group": "claude-and-gpt-models", "group_name": "Claude and GPT models", "period_s": 18000,
    "used_percent": 32.0, "resets_at": "2026-12-09T10:20:00Z", "observed_at": "2026-12-09T08:10:00Z"}]}]}
```

- `status`: `waiting` (assigned, not read yet), `installing` (waiting for tokscale), `ok`, `signed_out` (tokscale found no account of the agent on the machine), `provider_error` (tokscale reported an error for the agent; `message` in its words), `tool_failed` (see `tool.error`). `offline` is never sent by a source: the client library sets it when no route reaches the assigned machine.
- `attempted_at`: when the last attempt ended. `read_at`: when `accounts` were read. A failed attempt keeps the accounts of the last one that read them, so `read_at` may be older than `attempted_at`.
- `accounts`: one per account (Codex can be signed in to several). agy is one account whose quota groups are its windows' `group`, as in the example; its 5-hour window that has not started has no `resets_at`. `label`: the account as the login names it (an e-mail address) when tokscale gives one; shown to the user, never used as a key. `plan`: the subscription. `windows`: `RateLimitWindow` as in session readings (`docs/03-agents/03.03` §7.2): `window` is `five_hour` or `seven_day` where the window is one of those, else tokscale's label (a model name for a per-model weekly window); `used_percent` 0 to 100; `resets_at`; `period_s` the window's period in seconds, which ends at `resets_at` (from tokscale's label, see Periods below; absent when the label gives none); `group` and `group_name` the quota group the window meters (models metered together, with windows of their own): a key stable for the agent kind, never shown, and the group's name as tokscale gives it; absent for the account's one group; the windows of one group follow each other in tokscale's order; `observed_at` the reading's time.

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
- **Run.** `tokscale usage --json --no-spinner`, at most one at a time per machine, 60 s limit (`run_failed`). Each provider object of the output is matched to an agent: `Claude` → `claude`, `Codex` → `codex`, `Antigravity` → `agy`, `Grok` → `grok`; other providers (`Amp`) and unknown keys are ignored. Each object is one account, except `Antigravity`'s: tokscale writes one per quota group of agy's one account, the group in the account's place (its name in `account.label`, a slug of it in `account.id`), so the source reads them as one account at the first one's place, the windows in output order, each with `group` the object's `account.id` (else its `account.label`) and `group_name` its `account.label`; the account's `label` and `plan` come from the objects' `email` and `plan` when tokscale gives them. A provider object with `error` makes `provider_error`; an assigned agent with no object makes `signed_out`. Output that is not a JSON array is `output_unreadable`.
- **Periods.** tokscale gives no window's length, so the source sets `period_s` from the window's label (as tokscale writes it below); a label the table does not name gets none.

  | Provider | Label → `period_s` |
  | --- | --- |
  | `Claude` | `Session` 18000; `Weekly` 604800; any other label (a model's weekly window) 604800 |
  | `Codex` | `5h` 18000; `Weekly` 604800; `<n>d`, `<n>h`, `<n>m`, `<n>s` n times the unit; any other label (an additional limit such as `<name> 5h`) none |
  | `Antigravity` | `5h` 18000; `weekly` 604800 |
  | `Grok` | `Weekly` 604800; `Monthly` and `Credits` none (a month's length varies, and no start is given) |

- **Proxy.** Every request for this (registry metadata, tarball) goes through the machine's system proxy, and the tokscale process gets it as `HTTPS_PROXY`, `HTTP_PROXY`, `ALL_PROXY` and `NO_PROXY` (each also in lower case). When a proxy is set and fails, the request fails (`proxy_failed`); nothing falls back to a direct connection. A proxy set only by an automatic configuration script is `proxy_failed` too (the source cannot evaluate it), and tokscale is then not run. The system proxy is macOS's network settings (`scutil --proxy`: the HTTPS proxy, else the HTTP proxy through `CONNECT`, else the SOCKS proxy; the exceptions list goes direct and becomes `NO_PROXY`), elsewhere the process environment.

## What the client shows

The client library watches every machine whose route speaks `account_usage` and projects, per agent it can be read for, the agent's kind and name, its assignment from the newest copy (also from its own cache of the newest copy, for a cold start), and the reading of the assigned machine: that machine's `AgentUsageReading`, or `offline` (keeping the last reading it saw from that machine) when no route reaches it. Never another machine's reading. After a change of machine the projection shows `waiting` until the new machine's reading arrives.

**The Mac's sidebar footer: one display for account usage.** The sidebar footer's usage meters (03.03 §7.2) take an agent kind with an assignment from this projection: one meter per account and quota group of the reading (windows without a `group` are one group), titled with the agent's name and, when the group has one, its `group_name`, labelled with the plan and the account's label in the popover, and the session readings (`info.rate_limits`) of that kind are not drawn. An agent kind without an assignment keeps the session readings as before (only Codex records them). So each agent kind has one source for its meter, never two.

**Touch (iPhone and iPad).** The context ring's popover (the native composer's) keeps the session's context under its own heading. Under a second heading, Account Usage, it shows the block of the pane's account, then one entry that expands a list of agents and collapses it again (collapsed each time the popover opens): All Agents, the list of every agent; or, when the block is the agent kind's one account or its reading's state (the block shows that kind's reading whole), Other Agents, the list without that kind, and no entry when no other agent is listed. The iPad inspector's Info tab has an Account Usage section: the session's own reading first, as This Session, when the focused pane's session carries one, then the list of every agent with the focused pane's agent first; its rows keep the tab's row height, so a window there is one line: its name, the percent and the time left, without a bar or the clock time. Both are drawn from one rule (`AccountUsageRules.pane`) over the pane's agent kind and machine, the session's own `info.rate_limits`, this projection and the kinds hidden on this device; it never looks at an agent's name. The device only displays: no tokscale, no quota request, no credentials.

| Case | The block of the pane's account |
| --- | --- |
| The session carries its own `rate_limits` | Those windows, headed This Session, with their `observed_at` ("Updated …") when it is more than 10 minutes old |
| No session reading; the agent kind's reading has exactly one account | That account's windows, headed by the agent's name, the account's label and plan, and the reading machine when it is not the pane's machine; never headed as this session's |
| No session reading; the reading has several accounts | One line: which of them the session uses is not confirmed. No windows |
| No session reading; the agent kind is assigned and the reading is not `ok` | The reading's state in words (waiting, signed out, offline, …) |
| The agent kind is assigned nowhere | Nothing |

The pane without an agent, or with an agent kind hidden on this device, has no block. The list: every agent kind that is assigned and not hidden, the pane's kind first, then the order of Settings; per agent its name and the machine that reads it, then per account its label, plan and windows, or the reading's state when it is not `ok`. No account in the list is marked as the session's. In the popover a window is a row: its name, a bar, the percent, and the time left to `resets_at` with its clock time (as in the Mac's meter card). The ring, offered with a context reading, is also offered when the block or the list has something to show: it is then drawn empty, and the popover's context part says there is no reading yet. On a read-only device the ring's rule is unchanged: account usage alone does not offer it.

**Quota groups and the period mark.** Wherever windows are drawn (the Mac's meters and their popovers, the touch block and list, the Info tab), the windows of one `group` are drawn together, groups in the order they first appear: on the Mac one meter per account and group; on touch the group's `group_name` above its windows (in the Info tab a row of its own). Every bar carries the period mark (the widget's bars too), a thin vertical line at the elapsed share of the window's period: with `resets_at` and a `period_s` above 0, at `(now − (resets_at − period_s)) / period_s`, kept within 0 to 1; at the bar's start once `resets_at` has passed, until a newer reading moves it on (no period is invented); none without `period_s` or `resets_at`. It moves with the countdown's existing ticks; in the widget, with its timeline's entries. The Info tab's rows have no bar, so no mark.

**Shown on this device.** Settings › Account Usage (iPhone and iPad) lists the agents the sources can read (`AccountUsageState.agents`), each with a switch. Off: that agent's account usage is shown nowhere on this device (no block, no entry in the list, also for its sessions' own readings). The switches are kept on the device and never synced; every agent is shown by default, so an agent a source starts to read shows.

**The Home Screen widget (iPhone and iPad, small size).** It shows only usage limits, of up to three agents: the ones picked in Settings › Account Usage › Widget (the agents that have a reading, each with its mark; up to three, in the order picked or dragged; a fourth pick is refused, the others dim), else the first agents with a reading. The widget extension holds no connection: the app writes the projection, without the kinds and quota groups hidden on the device, as one small file into the App Group's container each time it changes, and asks WidgetKit to reload; the widget only reads it. Per agent it draws its mark and one figure, the share used of the window nearest its limit among its two shortest windows (of the account and quota group nearest its limit), and those two windows as bars, in the meters' meaning and colours (warning from 80 %, exhausted at 100 %); with one agent also its name, the windows' names and when the nearest one resets. A reading that is not `ok` is the agent dimmed with a short word (Signed out, Offline, Waiting, Unreadable). Its bars carry the period mark as the app's do, a line slightly longer than the slim bar is high with a clear gap on each side (so it reads by its shape in the accented and clear modes too); a window whose reset has passed has none. One label at the bottom says how old the reading is ("Updated now", "Updated 5 minutes ago", "Updated 3 hours ago"; the oldest `read_at` of the shown agents, ticked by the system), a little stronger once older than 30 minutes; with one agent it is under the reset countdown. The widget's timeline has an entry at each coming `resets_at`, so a bar empties at its reset without the app, one when the reading turns 30 minutes old, and the period marks' steps: one point of the narrowest bar (62 pt) of the shortest moving window's period (about 4.8 minutes for a five-hour window, 2.7 hours for a week), until that window's reset. At most 100 entries; when more were due, the timeline ends at the last step that fits and asks WidgetKit for a new one there. While the app is not in the foreground, the system wakes it now and then (an app refresh task): it connects, waits for a reading newer than the file's, writes it and ends within 20 s. A tap opens the app on Account Usage.

An agent kind whose reading has two or more quota groups also has a switch per group, named by its `group_name`: on touch right under the agent's switch while that one is on, on the Mac under the agent's row in Settings › Agents › Account Usage (usable on a read device too). Off: that group's windows are drawn nowhere on this device (meters, popovers, the block and the list, the Info tab, also its sessions' own readings with that `group`); an `ok` reading with every group off is not drawn at all; a reading that is not `ok` still shows its state. Kept on the device with the agent switches, never synced; every group is shown by default.

Settings (Mac, Settings › Agents › Account Usage): per agent, the machine (Off or one machine; offered: the machines whose route speaks `account_usage`, the assigned one even when offline) and the interval; per machine, the installed tokscale version, its state or error; the latest version across machines with an Update button; Check Now (`account_usage.check` on every machine with an assignment).

## Reason codes (`ApiError.code`)

| Code | When | `retry` |
| --- | --- | --- |
| `invalid_settings` | `configure` with a document that fails validation | `never` |
| `forbidden` | a write from a read device | `never` |
| `runtime_offline` | the machine is not reachable through this hub | `safe` |
| `protocol_unavailable` | the hub or the machine's source does not speak `account_usage` | `never` |

## Field classes

How the clients use each wire field (AGENTS.md section 3). These types never reach the chat page, so they are not in `agent-field-claims.json` (`RateLimitWindow` is claimed there: session readings carry it to the page); Swift tests of the settings, the meter and the touch rule cover the display and control fields.

| Field | Class | Use |
| --- | --- | --- |
| `UsageSettings.revision` | control | the newest copy is in force; an older copy is brought up to date |
| `UsageSettings.tool_version` | display | Settings: the version in force |
| `UsageAssignment.agent` | control | matches readings and `agents` |
| `UsageAssignment.machine_id` | display | Settings: the machine picker; the meter's popover names the machine; touch: the list names it, the block when it is not the pane's machine; control: whose reading is shown, which agents are listed |
| `UsageAssignment.interval_s` | display | Settings: the interval |
| `UsageAgent.kind` | control | the agent's identity, its mark (also the widget's); touch: matched to the pane's agent kind and to the kinds hidden on the device |
| `UsageAgent.name` | display | Settings rows, the meter's popover, the widget's heading with one agent and its Settings rows; touch: the block's and the list's headings, the switches of Settings › Account Usage |
| `UsageTool.state` | display | Settings: per machine |
| `UsageTool.version` | display | Settings: installed version per machine |
| `UsageTool.latest` | display | Settings: latest version, offers Update when above `tool_version` |
| `UsageTool.checked_at` | display | Settings: "Checked …" |
| `ToolError.code` | control | picks the remedy text (proxy, platform) |
| `ToolError.message` | display | Settings and the meter's popover |
| `AgentUsageReading.agent` | control | which meter |
| `AgentUsageReading.status` | display | the meter's state (offline, signed out, error, waiting); the widget's short word; touch: the state in words in the block and the list; control: `ok` shows the accounts |
| `AgentUsageReading.attempted_at` | display | popover: "Tried …" when it differs from `read_at` |
| `AgentUsageReading.read_at` | display | popover: "Updated …"; the widget: its one age label (the oldest shown), stronger once 30 minutes old, and when its timeline adds that entry |
| `AgentUsageReading.message` | display | popover and touch: the provider's error |
| `UsageAccount.label` | display | popover and touch: the account |
| `UsageAccount.plan` | display | popover and touch: the plan |
| `UsageAccount.windows` (`window`, `used_percent`, `resets_at`, `observed_at`, `group_name`, `period_s`; `group`) | display; `group` control | the meter's bars, as for session readings; touch: one row per window; `group_name`: the meter's and its popover's title, the group's heading in the touch popover and the Info tab, the label of the group's switch in Settings; `period_s`: the period mark's place on every bar (the Mac's meter and popover, the touch popover, the widget) and the widget's timeline steps; `group`: one meter (Mac) or one section (touch) per group, the key of the device's group switch |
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

Not proven: agy's quota groups are read as tokscale's code writes them; no real agy reading through tokscale has been seen (the groups' names and ids, the unused window without `resets_at`; `docs/03-agents/03.04-agent-capabilities.md` R78).

Not built as described: `provider_error`. tokscale 4.25.0 and 4.26.0 print only the objects they could read with `usage --json`; a provider's failure is not in the output. A provider tokscale fails to read therefore has no object and reads as `signed_out`, and the last good reading's accounts are cleared. The `error` objects in the source's test data are written from an assumed shape.

Quota groups and periods (`group`, `group_name`, `period_s`) reach the apps' rules: one meter per group titled by the group's name on the Mac, one section per group on touch and a group row in the iPad's Info tab, the device's group switches kept and applied (`AppPreferences.hiddenUsageGroups`), and where each bar's period mark sits (`UsageMeters.elapsed`). The views draw them: the period mark on every bar, the group's name above its windows on touch, the group switches in Settings on the Mac, iPhone and iPad. Not proven: the Mac's meters, cards and switches have not been clicked through, and the mark's legibility on a 4 pt bar has not been seen on real screens.
