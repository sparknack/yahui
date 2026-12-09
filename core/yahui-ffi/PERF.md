# The GUI's data path: measurements

Benchmarks: `src/perf.rs` (constructed data, no hub, no agent).

```sh
cargo test -p yahui-ffi --release --lib perf:: -- --ignored --nocapture --test-threads=1
```

Each row follows the real path: the notification's bytes as the connection
reads them → the router and the watch decode them → the reducer → what Swift
pulls through the FFI on the event (`ChatSession.refresh`: `header()`, the
item stamps, the changed items; `AppModel.flush`: the machine's catalog and
the sidebar). Columns:

- **µs/op**, **allocs/op**: Rust only (release, one core of the build
  machine; a guide, not a guarantee — the machine is shared and noisy).
- **FFI bytes/op**: what UniFFI lowers for Swift to decode, per event.
- **page bytes/op**: JSON that `ChatSession` then pushes into the chat page
  (`yahuiChat.apply`: the header object and the upserted items).
- **items encoded**: items serialised to JSON for the page.
- **stamps crossing**: `(id, revision)` pairs Swift receives and diffs on
  the main actor.

Data: items cycle prompt (80 B) · 5 tool calls · 4 answers (400 B); one turn
per 10 items. Catalog: 10 machines × 5 workspaces × 10 tabs × 1 pane.

## Baseline

| scenario | µs/op | allocs/op | FFI bytes/op | page bytes/op | items encoded | stamps crossing |
|---|---:|---:|---:|---:|---:|---:|
| text delta, 2000 items | 3356.9 | 25009 | 65528 | 38420 | 1 | 2000 |
| live-state change, 2000 items | 3075.6 | 24994 | 63041 | 36018 | 0 | 2000 |
| text delta + outbox settle, 2000 items | 3421.0 | 25022 | 67338 | 40230 | 1 | 2000 |
| text delta, 20000 items | 96573.8 | 247678 | 652911 | 363802 | 1 | 20000 |
| live-state change, 20000 items | 96017.8 | 247663 | 652039 | 363017 | 0 | 20000 |
| text delta + outbox settle, 20000 items | 94792.7 | 247691 | 653100 | 363991 | 1 | 20000 |
| open: snapshot of 200 (of 2000) + first pull | 2183.9 | 20062 | 112140 | 93509 | 200 | 200 |
| load earlier: page of 200 into 1800 | 4564.7 | 23555 | 168300 | 125579 | 200 | 2000 |
| open: snapshot of 200 (of 20000) + first pull | 1974.8 | 20062 | 113700 | 94269 | 200 | 200 |
| load earlier: page of 200 into 19800 | 44040.6 | 59563 | 758600 | 453279 | 200 | 20000 |
| catalog: one pane's status, 10 machines × 50 panes | 5442.5 | 49236 | 117192 | 0 | 0 | 0 |
| terminal: one 64 KiB output event, decode | 62.9 | 48 | 0 | 0 | 1 | 0 |

Not measured here (Swift, cannot run on Linux): decoding the FFI bytes,
building the `[id: revision]` dictionary and diffing it (main actor), and
WebKit evaluating `page bytes` of script per event.

Baseline notes: the two "load earlier" rows include dropping the previous
state (about 25–30 ms of the 44 ms at 20,000); the catalog row does not
include the ten extra catalog copies `SidebarModel` made per flush.

## After

| scenario | µs/op | allocs/op | FFI bytes/op | page bytes/op | items encoded | stamps crossing |
|---|---:|---:|---:|---:|---:|---:|
| text delta, 2000 items | 18.5 | 185 | 38665 | 2749 | 1 | 1 |
| live-state change, 2000 items | 14.1 | 156 | 36162 | 347 | 0 | 0 |
| text delta + outbox settle (stop), 2000 items | 20.0 | 196 | 40475 | 4559 | 1 | 1 |
| text delta + outbox settle (prompt), 2000 items | 21.4 | 199 | 42284 | 6368 | 1 | 1 |
| text delta, 20000 items | 55.9 | 185 | 364049 | 1131 | 1 | 1 |
| live-state change, 20000 items | 48.0 | 156 | 363161 | 346 | 0 | 0 |
| text delta + outbox settle (stop), 20000 items | 50.8 | 196 | 364238 | 1320 | 1 | 1 |
| text delta + outbox settle (prompt), 20000 items | 52.0 | 199 | 364427 | 1509 | 1 | 1 |
| open: snapshot of 200 (of 2000) + first pull | 1886.6 | 20065 | 112153 | 93509 | 200 | 200 |
| load earlier: page of 200 into 1800 | 3294.9 | 20608 | 144223 | 125579 | 200 | 200 |
| open: snapshot of 200 (of 20000) + first pull | 1923.6 | 20065 | 113713 | 94269 | 200 | 200 |
| load earlier: page of 200 into 19800 | 5305.2 | 20612 | 472723 | 453279 | 200 | 200 |
| catalog: one pane's status, 10 machines × 50 panes | 2134.7 | 18947 | 117192 | 0 | 0 | 0 |
| terminal: one 64 KiB output event, decode | 57.1 | 29 | 0 | 0 | 1 | 0 |

What changed:

- The reducer applies a patch to the touched items only.
- The watch keeps a change journal, so Swift pulls `item_changes(since:)` instead of every stamp.
- The header's turns JSON is cached per turns version, and Swift leaves unchanged turns out of the page push.
- The outbox settles without sorting.
- Catalogs are shared (`Arc`, copy on write) instead of copied.
- Notification params are moved, not cloned.

The FFI bytes left on a delta are the header's turns JSON. It still crosses
on every event, and Swift drops it when unchanged. "Open" is the cost of the
200 items themselves.
