# Latency traces (`trace`, `timing`, `traces`, `trace.submit`)

Implemented by `core/yahui-protocol/src/trace.rs` (types, the record check, the clock estimate) and the envelope members in `core/yahui-protocol/src/jsonrpc.rs`. What traces are for, what is traced and where they are kept: [docs/02-gateway/02.04](../docs/02-gateway/02.04-network-observability.md) "Latency traces".

Only a device whose Latency debug switch is on sends any of this. With it off, no request carries `trace`, so no response carries `timing` and no push carries `traces`, and the hub and the source keep nothing for traces.

## Envelope members

| Member | On | Set by | Meaning |
| --- | --- | --- | --- |
| `trace` | request | the device; a hub keeps it when it forwards | The trace id: 16 to 32 lowercase hex digits drawn at random for one user action. Every request of that action carries it. A server takes a request whose `trace` is not a trace id as untraced. |
| `timing` | response | the source (`source`), then the hub (`hub`) | On every response to a request with `trace`, errors included. |
| `traces` | notification | the source (`source_ms`, `steps`), then the hub (`hub_ms`) | The traces this push follows ("Marks"). |

They are envelope members, like `caller`: params and results stay as they are, and any method can be traced. Field classes (AGENTS.md §3): everything on this page is `unused` by the GUI. The client library consumes it; the GUI only tells the library the moments it alone sees (a state reached, a paint).

## Clocks

Each process measures on its own monotonic clock, in whole milliseconds. A server hop's reference for a trace is the arrival there of the trace's first request; its `at_ms` and `*_ms` values count from it. The device's reference is the start of the action. No wall-clock time travels.

```mermaid
sequenceDiagram
    participant D as Device
    participant H as Hub
    participant S as Source
    participant B as Herdr
    D->>H: request + trace (sent_ms)
    H->>S: request + trace, caller
    S->>B: backend call (a step)
    B-->>S: 
    S-->>H: response + timing.source
    H-->>D: response + timing.hub, timing.source (received_ms)
    S-->>H: push + traces [id, source_ms, steps]
    H-->>D: push + traces [id, source_ms, hub_ms, steps]
    D->>H: trace.submit (the record)
```

The device places each hop's reference on its own clock from the exchanges it made anyway, as NTP does with four timestamps. A request written at `sent_ms` and answered at `received_ms`, of which the hop spent `ms`, spent the rest outside the hop. If the way there took as long as the way back, it reached the hop at `sent_ms + outside / 2`, give or take `outside / 2`; the hop's reference is that minus the request's `at_ms`. Of a trace's requests, the one with the smallest error gives the estimate (`TraceClock::estimate`). A push the source sent at `source_ms` then left at `clock.source.at_ms + source_ms` on the device's clock (`TraceClock::sent_ms`), and the rest up to its `received_ms` was transit.

## Timing (responses)

```text
Timing     {hub?: HopTiming, source?: HopTiming}   // source absent when the hub answered itself
HopTiming  {at_ms, ms, steps?: [Step]}             // at_ms: this request's arrival after the hop's reference
                                                    // ms: request read → response queued
Step       {op, at_ms, ms, code?}                  // at_ms after the hop's reference; code: error code if it failed
```

A hop's `steps` are its work for the trace that ended since it last reported the trace to this connection. Work that ends after the response goes on the trace's next mark. `op` is a word:

| `op` | Hop | What |
| --- | --- | --- |
| `forward` | hub | The request sent to the source until its response read: the hub ↔ source link plus the source's `ms`. |
| `journal` | source | The command record made durable. |
| `backend.<call>` | source | One call into its backend: `execute` (a management command), `agent_input`, `launch_agent`, `launch_input`, `terminal_screen`, `terminal_process`, `open_view`, `snapshot`, `worktree_list`. |
| `herdr.<method>` | source (Herdr backend) | One call of Herdr's API inside a backend call: `herdr.agent.start`, `herdr.agent.prompt`, `herdr.tab.create`, … |

## Marks (pushes)

```text
TraceMark  {id, source_ms?, hub_ms?, steps?: [Step]}
```

A source marks a notification it sends on a client connection (`caller.client_id`) with each trace of that connection whose latest request reached it at most 120 s ago (`MARK_WINDOW_MS`) and named what the notification concerns:

| Notification | Marked for a trace whose requests named |
| --- | --- |
| `watch.event` `catalog.patch` | anything on this machine (the catalog is the machine's) |
| `watch.event` `agent.patch`, `agent.reset` | the watch's conversation (`conversation_id`) or its terminal (`target.terminal_id`) |
| `terminal.view.event` | the view's terminal |
| `command.updated` | that command (`command_id`) |

`source_ms` is when the source sent the push; `steps` its work for the trace that ended since it last reported the trace to this connection. When the hub sends a push on, it sets `hub_ms` on each mark of a trace it forwarded for that client connection and drops the other marks. A push the hub makes itself carries `hub_ms` only. A server keeps at most 16 traces per client connection (`OPEN_TRACES_MAX`); the oldest goes first.

## `trace.submit` (client → hub; never forwarded)

| Method | Params | Result |
| --- | --- | --- |
| `trace.submit` | `TraceRecord` | `{stored: bool}` (`false`: the hub could not write its store; the device does not retry) |

The device sends one record per trace when the trace ends (`done`, `failed`, `cancelled`, or its time limit), to the hub that carried the trace's first request. While that connection is down it keeps up to 32 records, dropping the oldest, and sends them when the connection is back. Any authenticated device may submit, read devices included. The hub refuses a request over 64 KiB (`too_large`) and a record that fails `TraceRecord::check` (JSON-RPC `invalid_params`): an id that is not a trace id, a string that is not a word, more than 64 events, requests or pushes, or more than 32 steps in one place. A **word** is lowercase ASCII letters, digits and `. _ : -`, starts with a letter or digit, and is at most 64 bytes: message text, paths and anything with spaces or slashes fail it. `trace.submit` is counted under the purpose `debug` ([network-debug.md](network-debug.md)).

```text
TraceRecord   {id, action, outcome, end?, ms, client: TraceClient,
               events?: [ClientEvent], requests?: [TracedRequest], pushes?: [TracedPush],
               pushes_dropped?, clock?: TraceClock}
TraceClient   {platform, build, route, machine_route?, network?}
ClientEvent   {what, at_ms}
TracedRequest {method, kind?, sent_ms, received_ms?, result?, reason?, timing?, bytes_out?, bytes_in?}
TracedPush    {what, received_ms, source_ms?, hub_ms?, steps?, bytes?}
TraceClock    {hub?: ClockOffset, source?: ClockOffset}
ClockOffset   {at_ms, error_ms}       // the hop's reference on the device's clock, ± error_ms
```

- `outcome`: `done`, `timeout`, `failed`, `cancelled` (the user left the action before its end: closed the pane, switched away, sent the app to the background). `end`: the last state reached (with `done`, the action's end word below), or the reason or error code with `failed`. `ms`: from the start of the action to its end or time limit.
- `client`: `platform` (`mac`, `iphone`, `ipad`); `build` (the app's version and build as one word, `1.4.0-212`); `route`, how the device reached the hub (`local_socket`, `tls`, `relay`, `tailnet`: through the device's own Tailscale node); `machine_route` (`direct`, `via_hub`, `relay_direct`, `relay_via_hub`); `network` (`wifi`, `cellular`, `wired`, `other`).
- `events`: moments only the device sees, in order (words below).
- `requests`: in the order sent. `kind`: a `command.submit`'s kind. `result`: `ok`, a command's state, or the error code; `reason`: a refusal's `error.details.reason`. `bytes_out` / `bytes_in`: the frames' sizes as written on the wire (compressed when they were).
- `pushes`: marked pushes in the order read, at most 64: the first 63 and the last; `pushes_dropped` counts the rest. `what`: a `watch.event`'s type, else the notification's method.

### Actions

| `action` | Starts at | Ends (`done`) with `end` | Events on the way |
| --- | --- | --- | --- |
| `message.send` | Send pressed | `shown`: the agent's record of the message took its outbox entry's place on screen | `in_record`, `painted` |
| `tab.create` | New Tab chosen | `painted`: the new tab selected and its pane's first content drawn | `shown` (in the tab bar) |
| `pane.split` | Split chosen | `painted`: the new pane's first content drawn | `shown` |
| `tab.close` | Close confirmed | `removed`: the tab left the tab bar because the catalog dropped it | |
| `pane.close` | Close confirmed | `removed` | |
| `agent.start` | an agent picked for a new tab or split, or Start Agent in a shell | the launch's first stop: `launch.ready`, `launch.asking`, `launch.needs_terminal` or `bound` | `shown`, every `launch.<state>`, `painted` |
| `launch.answer` | an option of the launch's ask pressed | the launch left `asking`: `launch.ready`, `launch.needs_terminal` or `bound` | |
| `pane.open` | a pane opened or switched to (a tab switch, a focus change, a tap in a list) | `painted`: its newest content drawn (chat: the newest messages; terminal: the first screen); `cached` when a preload had drawn it and nothing was waited for | `cache_shown` |
| `history.older` | the top of the loaded messages reached | `painted`: the older messages drawn; `none` when there were none | |
| `request.answer` | an option of a request card pressed | `gone`: the card left because the request is no longer pending | |
| `agent.stop` | Stop pressed | `stopped`: the first frame drawn in which `agent.interrupt` is no longer available, or in which the stop's outbox entry, on its way or delivered, has left (it leaves once the agent no longer works); the page goes by these, never by the activity or the composer's other states | |
| `command.unblock` | Unblock pressed (a command of this device, another device's command holding the write gate, or a launch) | `freed`: the command no longer holds the terminal (the write gate free of it, or the launch gone) | |
| `attachment.upload` | a file picked | `ready`: the upload finished and the attachment can be sent | |
| `app.foreground` | the app became active | `fresh`: connected, the catalog applied and the visible pane's content drawn again | `connected`, `catalog`, `painted` |
| `app.cold_start` | the process started | `painted`: the first list drawn from the hub's data | `cache_shown`, `connected` |

Event words: `shown` (the app's model reached the state), `painted` (the frame showing it was drawn), `cache_shown` (content from the device's cache drawn), `connected` (the hub answered `session.hello`), `catalog` (a catalog snapshot applied), `in_record` (the agent's record of a sent message arrived), `launch.<state>` (`launch.starting`, `launch.asking`, `launch.ready`, `launch.needs_terminal`), `bound` (the agent's session bound: the chat).

Time limits: 60 s; `agent.start` 120 s; `attachment.upload` 300 s.

## The hub's store

`<hub state dir>/traces/traces.jsonl`, one `StoredTrace` per line: `{stored_at, trace}`, `stored_at` the hub's Unix time in ms, `trace` the record encoded again from its type (members the type does not have are not stored). When a line would take the file past 4 MiB, the file becomes `traces.1.jsonl` (replacing the one before) and a new file starts: at most 8 MiB on disk. Folder 0700, files 0600. The hub sends traces nowhere.

## Example

A `tab.create` from an iPhone over a relay. The source's reference falls at 75 ms ± 72 on the phone's clock (request 1 spent 280 − 137 = 143 ms outside the source), so the catalog patch left the source at 215 ms and took 81 ms to reach the phone.

```json
{"jsonrpc": "2.0", "id": "41", "method": "trace.submit", "params": {
  "id": "5f0c2a9e41d87b36", "action": "tab.create", "outcome": "done", "end": "painted", "ms": 612,
  "client": {"platform": "iphone", "build": "1.4.0-212", "route": "relay",
             "machine_route": "relay_via_hub", "network": "cellular"},
  "events": [{"what": "shown", "at_ms": 298}, {"what": "painted", "at_ms": 612}],
  "requests": [
    {"method": "command.submit", "kind": "tab.create", "sent_ms": 4, "received_ms": 284, "result": "submitted",
     "timing": {"hub": {"at_ms": 0, "ms": 141, "steps": [{"op": "forward", "at_ms": 1, "ms": 139}]},
                "source": {"at_ms": 0, "ms": 137, "steps": [{"op": "journal", "at_ms": 0, "ms": 2},
                                                            {"op": "backend.execute", "at_ms": 2, "ms": 133}]}},
     "bytes_out": 301, "bytes_in": 388},
    {"method": "terminal.view.open", "sent_ms": 300, "received_ms": 590, "result": "ok",
     "timing": {"hub": {"at_ms": 440, "ms": 22}, "source": {"at_ms": 441, "ms": 20}}}
  ],
  "pushes": [{"what": "catalog.patch", "received_ms": 296, "source_ms": 140, "hub_ms": 143, "bytes": 912}],
  "clock": {"hub": {"at_ms": 73, "error_ms": 70}, "source": {"at_ms": 75, "error_ms": 72}}
}}
```
