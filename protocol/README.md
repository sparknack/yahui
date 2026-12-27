# Yahui wire protocol (`yahui/1`)

Optional machine telemetry: [CPU and memory snapshots](machine-resources.md).

> The authoritative types are in `core/yahui-protocol/src/` (Rust). The `conversation.*` methods named below belonged to the Go gateway (since removed); conversations are now read with `agent.watch` (docs/03-agents); what a watch carries before anything is opened (`view`, `preload`, `agent.items`) is in [agent-timeline-views.md](agent-timeline-views.md); starting an agent in a terminal's shell (`agent.launch`, `Terminal.launch`, `Runtime.launchers`) is in [agent-launch.md](agent-launch.md). Pages here that describe the Go gateway say so at their top.

The wire, schema and Bonjour identifiers use the `yahui` namespace.

Each UTF-8 JSON message has a four-byte unsigned big-endian byte length. Payload length is 1..4194304. A payload whose first byte is `0x00` is not JSON but a binary stream frame `0x00 | kind u8 | stream_id u64 BE | body` (port forwarding, docs/01-overview/01.06-forwarding.md; attachment uploads, docs/01-overview/01.07-attachments.md; media file streams, docs/01-overview/01.04-files.md). JSON-RPC 2.0 requests have string or numeric IDs; batches and notifications from clients are unsupported. No version compatibility layer. Decimal sequences/revisions are strings. Business error is `{"code":-32000,"message":"...","data":{"code":"binding_changed","message":"...","retry":"user_action"}}`; retry is `safe|after_resync|user_action|never`.

**Compressed frames.** The client lists the frame codecs it decodes in `session.hello` params `compression` (`["deflate"]`, preferred first). The hub names the one it agrees to in the result's `compression`, or leaves the field out: then nothing is compressed on that connection, which is also what a peer that does not know the field gets. Once agreed, either side may send any JSON payload as `0x01` followed by its raw DEFLATE (RFC 1951); the receiver inflates it (at most 4194304 bytes, else the connection ends) and handles the result as that JSON payload. Each payload is compressed on its own: no dictionary or window carries from one frame to the next. The hub compresses from the frame after the hello's answer, the client from the frame after it has read that answer; the hello, its answer, the requests written before the answer (`machines.watch`), pairing frames and stream frames (`0x00`) are never compressed. A sender compresses a payload only from 256 bytes and only when that makes it smaller. The hub agrees only on device connections (TLS, direct or relayed), never on its local socket. Byte counters (Network Debug) count frames as written. Hub ↔ source links do not compress (a local socket, or ssh, whose own `Compression` option applies). Why per frame and what this means for size observers: docs/02-gateway/02.07-pairing-and-devices.md "The secure channel".

All business connections require verified current device authentication. `session.hello` must precede business requests and its device ID must match mTLS identity. A client may write requests right after `session.hello` without waiting for its answer: the hub handles a connection's frames in order, so they are answered after the hello (and dropped with the connection when the hello is refused); the client sends `machines.watch` that way. The same authenticated stream carries request responses and `watch.event` notifications. The watch snapshot response is enqueued before its first notification. Queues are bounded at 4 MiB; overflow ends the watch/connection and requires a new snapshot. Reconnect never replays notifications or input.

The catalog's wire fields and examples are in [catalog.md](catalog.md). A catalog snapshot is `{machine_id, revision, home?, runtimes, workspaces, tabs, panes, terminals}`: `machine_id` and the decimal `revision` are required, a collection left out is empty. `catalog.patch` data contains required `machine_id` and decimal `base_revision/revision`, `upserts` with changed complete replacement objects in the runtimes/workspaces/tabs/panes/terminals collections, and `deletes` of `{entity, id}` with singular `entity: runtime|workspace|tab|pane|terminal`; `upserts`, each of its collections and `deletes` may be left out (empty). Machines are not in the catalog (`machines.watch`), there is no sidebar on the wire, and `home` is only in snapshots. One patch applies atomically after machine, base-revision and relationship validation; a rejected patch keeps the last good state and the client watches again. Full snapshots replace authoritative sets.


`conversation.items_upserted` data is `{conversation_id,generation,items,revision}`. `conversation.updated` data is the complete Conversation object. `conversation.reset` data is `{conversation_id,generation,reason}` and ends that watch. All item replacements are complete items; generation and revision must be checked before merge. `conversation.get` wraps `{cache_epoch,snapshot}`. History returns `{cache_epoch,items,generation,before_cursor,has_more,index_state}`.

`command.submit` and `command.get` return the Command object directly. Dedup uses device+command ID and canonical typed request SHA-256; same ID/different request is rejected. A submitted command confirms upstream input submission only. Outcome unknown is never retried as a new command, and holds the terminal gate cleaning until external resolution (except `agent.launch`, whose launch state on the terminal decides: [agent-launch.md](agent-launch.md)). Prompt text is never persisted by the journal.

Latency traces add three envelope members, set only while a device traces an action: `trace` on requests, `timing` on their responses, `traces` on the pushes that follow them; and the hub-only `trace.submit` ([latency-traces.md](latency-traces.md)).

Copying a rendered terminal's selection as the terminal holds it, wrapped lines joined (`terminal.view.read_selection`, the frame facts `top_row` and `content_revision`), is in [terminal-selection.md](terminal-selection.md).

A size per terminal of a tab view (`terminal_sizes` in the open result, `terminals` in the open and in `resize`; stream size changes in order with the bytes, and what a stream `full` frame holds) is in [terminal-sizes.md](terminal-sizes.md).

`terminal.view.open` carries the view's `theme` (required, the shape of the `theme` input: `{appearance, foreground, background, palette}`, colours `#rrggbb`). A theme is state of the view like its size: the view has it from its first native connection on, before anything brings that connection to the front, and keeps it over native reconnects; a client that reopens a view opens it with the latest theme. A later change goes as the `theme` input. Example (`request` in `core/yahui-protocol/tests/fixtures/messages/terminal_view_open.json`):

```json
{"jsonrpc":"2.0","id":"req-20","method":"terminal.view.open","params":{"machine_id":"machine-1","runtime_epoch":"run-1","tab_id":"tab-1","cols":120,"rows":40,"theme":{"appearance":"light","foreground":"#24292f","background":"#ffffff","palette":["#24292f","#b42318","#1a7f37","#9a6700","#0969da","#8250df","#1b7c83","#6e7781"]}}}
```

User-made workspace groups (`groups.watch`, `groups.create` and the other writes, routed to the machine that holds them) are in [workspace-groups.md](workspace-groups.md).

The agents' account usage read by tokscale on one chosen machine per agent (`account_usage.watch`, `account_usage.configure`, `account_usage.check`; the settings copied to every machine) is in [account-usage.md](account-usage.md).

Examples contain synthetic data only (`network-debug-example.json`). Transport pairing has a separate bounded handler documented in [docs/02-gateway/02.07](../docs/02-gateway/02.07-pairing-and-devices.md).

The Go wire types these documents were first written against were deleted with the Go implementation; the Rust types are in `core/yahui-protocol`. The Go-era examples and the generated pane-agent schema were removed with the old Swift client that read them.

Unbound terminals may offer explicit [session-panel verification](agent-session-verification.md), including agents using a shared server; the binding it makes then takes every input like any other and is kept over a restart of the source.
