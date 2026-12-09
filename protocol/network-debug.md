# Network Debug wire (`network.*`)

Implemented by `core/yahui-protocol/src/network.rs` (types), `core/yahui-hub/src/netdebug.rs` (hub), `core/yahui-source/src/server.rs` (source) and `core/yahui-client/src/network.rs` (client report). What the numbers mean: [docs/02-gateway/02.04](../docs/02-gateway/02.04-network-observability.md).

Every frame of these methods, requests, responses and notifications, on every link, is counted under the purpose `debug`. That is the tag a viewer uses to leave Network Debug's own traffic out. `source.ping` and the latency traces' `trace.submit` ([latency-traces.md](latency-traces.md)) are counted there too.

## Hub methods (client → hub; never forwarded)

| Method | Params | Result |
| --- | --- | --- |
| `network.snapshot` | `{}` | `HubNetwork` |
| `network.watch` | `{interval_ms?}` (default 1000, clamped to 250..=10000) | `{watch_id, snapshot: HubNetwork}`, then a `network.update` notification every interval |
| `network.unwatch` | `{watch_id}` | `{closed: bool}` |
| `network.reset` | `{}` | `{reset: true}`. Zeroes the hub's meters and those of every online source. Needs `control` permission; a read device gets `forbidden`. |

`network.update` params: `{watch_id, snapshot: HubNetwork}`. A watch ends with `network.unwatch` or with its connection. Reading needs only an authenticated connection (read devices included).

## Source methods (hub → source)

`network.snapshot` → `SourceNetwork`; `network.reset` → `{reset: true}`. The hub calls them on its link (2 s timeout) only while a client holds a watch, asks for a snapshot or resets.

## Shapes

```text
LinkTraffic   {age_ms, latency: round_trip|handling|call|none, purposes: [PurposeTraffic]}
PurposeTraffic{purpose, in: Flow, out: Flow, recent: [Window x3: 1 s, 10 s, 60 s], requests?: Latency}
Flow          {bytes, messages}
Window        {window, secs, in: Flow, out: Flow}     // secs: complete seconds covered (< window on a young link)
Latency       {count, errors, avg_us, p50_us, p95_us, max_us, last_us}  // percentiles: last 128 requests
Coverage      {note, measured: [string], excluded: [string]}

HubNetwork    {process: {role: "hub", process_id, uptime_ms}, coverage, clients: [HubClient], sources: [HubSource]}
HubClient     {id: "conn-N", device_id, route: local_socket|tls, requester, connected_ms, traffic: LinkTraffic}
HubSource     {key, label, machine_id?, transport: local|ssh, connection, last_error?,
               traffic: LinkTraffic, source?: SourceNetwork, source_error?}
SourceNetwork {process: {role: "source", …}, machine_id, connections: [SourceConnection], herdr: LinkTraffic}
SourceConnection {id: "conn-N", this_link, connected_ms, traffic: LinkTraffic}
```

`purpose` is one of `catalog`, `agent`, `terminal_output`, `terminal_input`, `screen`, `management`, `forward`, `other`, `debug`. A purpose with no traffic and no requests since `age_ms` ago is omitted. `in` and `out` are as seen by the process that measured them. `latency` says what `requests` timed: `round_trip` (the measuring side sent them), `handling` (it answered them), `call` (calls into Herdr), `none` (counts only, no timing).

`HubClient.traffic` is the hub's view of a client connection. `HubSource.traffic` is the hub's side of a machine link; it is kept across reconnects. `SourceConnection.this_link` marks the source connection that is this hub's link; the hub matches it with the `connection.id` of the source's hello. `SourceNetwork.herdr` is the source ↔ Herdr boundary (local, not network). Its `in` is what Herdr returned and its `out` is what was sent to Herdr.

## Client report (yahui-client / FFI)

`NetworkDebugFeed.next()` (FFI) returns a `ClientNetwork` as JSON:

```text
ClientNetwork {taken_at_unix_ms, coverage, hubs: [ClientHub]}
ClientHub     {index, gateway_id, route, connected, last_error?,
               traffic: LinkTraffic,        // the app's view of its link to the hub (round trips)
               hub?: HubNetwork, hub_age_ms?, hub_error?}
```

[`network-debug-example.json`](network-debug-example.json) is a synthetic `ClientNetwork`. `yahui-client` checks that it is exactly what the Rust types produce, and the app's AppState tests decode it.

## `source.ping` (client → source, routed by `machine_id`)

`{machine_id}` → `{}`: one round trip to a machine's source, routed by the hub like any machine request (also on a machine hub's direct route). Read permission suffices; counted under `debug`. A source before it answers `-32601` method not found, which a client may take as the same round trip. Sent only by the iPhone's network debug capsule when it probes (docs/02-gateway/02.04, "Wire bytes and probes").

