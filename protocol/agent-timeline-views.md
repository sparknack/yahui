# Agent timeline views (`agent.watch` `view`, `agent.items`)

Wire fields and examples for loading a conversation by what is drawn. Design and GUI use: [03.03 §8.1–§8.3](../docs/03-agents/03.03-message-representation.md). Types: `core/yahui-protocol/src/agent/transport.rs` (`TimelineView`, `AgentItemsParams`, `AgentItemsResult`, `PAGE_MAX_BYTES`) and `item.rs` (`Item.head`, `WorkRun`). The complete examples, checked by the protocol's tests, are in `core/yahui-protocol/tests/fixtures/agent/timeline_views.json`.

## Fields

| Where | Field | Values |
| --- | --- | --- |
| `agent.watch` params | `view` | `full` (default, left out) · `surface` |
| `agent.watch` params | `preload` | `true`: kept ahead of need; left out when false |
| `agent.watch` params | `limit` | view entries (items and `work` runs; not the members carried beside a run), default 60, max 200 |
| `agent.history` params | `view` | the view of the watch the page continues |
| item envelope | `head` | `true`: a work item without its bodies; left out when false |
| item | `kind: "work"` | `last_position` (decimal string), `tool_calls`, `reasoning`, `messages` (left out when 0), `files_changed`, `added_lines`, `removed_lines` (left out when unknown) |
| `agent.items` params | `machine_id`, `conversation_id`, `generation` | required |
| `agent.items` params | `ids` · `runs` | exactly one: item ids (max 200), or `work` item ids whose members are read |
| `agent.items` params | `head`, `since` | heads instead of whole items; only revisions above `since` |
| `agent.items` params | `before`, `limit` | either list is paged from the end as `agent.history`: the page before a previous result's `page.before`; `limit` default 60, max 200 |
| `agent.items` result | `generation`, `items`, `page` | `page` (`{before?, has_more, index_state}`): while `has_more`, the same request with `before: page.before` reads the rest |
| every page | 128 KiB | a snapshot, history page or items result ends once its encoded items pass 128 KiB (at least one entry); `has_more` is then true |
| `watch.closed` | reason `evicted` | the source ended a preload watch to make room for a watch without `preload` |

Errors: a stale `generation` is `resync_required`; `ids` and `runs` together, or neither, is `invalid_params`.

## Examples

A pane opens (the snapshot carries prompts, answers, working messages and events whole, each run of work as one `work` item, live calls as heads):

```json
{"jsonrpc":"2.0","id":7,"method":"agent.watch","params":{"machine_id":"machine-a","conversation_id":"conv-v","limit":60,"view":"surface"}}
```

```json
{"id":"w:i2","position":"200","revision":"4","turn_id":"t1","created_at":"2026-12-07T10:00:05Z","kind":"work",
 "last_position":"400","tool_calls":2,"reasoning":1,"files_changed":1,"added_lines":3,"removed_lines":3}
```

```json
{"id":"i10","position":"1000","revision":"10","turn_id":"t2","head":true,"kind":"tool_call","call_id":"call-10",
 "name":"Bash","tool_kind":"execute","state":"running","summary":"go test ./cache/...",
 "display":{"type":"shell","command":"go test ./cache/..."},"started_at":"2026-12-07T10:03:10Z"}
```

A neighbouring pane is preloaded (as deep as an ordinary open; `watch.close` cancels it):

```json
{"jsonrpc":"2.0","id":8,"method":"agent.watch","params":{"machine_id":"machine-a","conversation_id":"conv-w","limit":60,"view":"surface","preload":true}}
```

A fold opens (its run's members as heads), then a row opens (its whole item):

```json
{"jsonrpc":"2.0","id":9,"method":"agent.items","params":{"machine_id":"machine-a","conversation_id":"conv-v","generation":"g7.0","runs":["w:i2"],"head":true}}
{"jsonrpc":"2.0","id":10,"method":"agent.items","params":{"machine_id":"machine-a","conversation_id":"conv-v","generation":"g7.0","ids":["i4"]}}
```

Whole items of a fold, more than one page holds: the first result carries the newest (here only `i4`) and says where the rest starts; the same ids are asked again before it:

```json
{"generation":"g7.0","items":[{"id":"i4","position":"400","revision":"4","kind":"tool_call","...":"..."}],"page":{"before":"g7.0:400","has_more":true,"index_state":"ready"}}
{"jsonrpc":"2.0","id":11,"method":"agent.items","params":{"machine_id":"machine-a","conversation_id":"conv-v","generation":"g7.0","ids":["i2","i4"],"before":"g7.0:400"}}
```

An open fold whose `work` item moved to revision 13, holding members up to revision 11:

```json
{"jsonrpc":"2.0","id":12,"method":"agent.items","params":{"machine_id":"machine-a","conversation_id":"conv-v","generation":"g7.0","runs":["w:i10"],"head":true,"since":"11","limit":60}}
```

A patch of a surface watch: the run moved, the live call ended (its head leaves the carried set with this patch):

```json
{"conversation_id":"conv-v","generation":"g7.0","base_revision":"12","revision":"13","items":[
 {"id":"w:i10","position":"1000","revision":"13","turn_id":"t2","kind":"work","last_position":"1100","tool_calls":2},
 {"id":"i10","position":"1000","revision":"13","turn_id":"t2","head":true,"kind":"tool_call","call_id":"call-10","name":"Bash",
  "tool_kind":"execute","state":"failed","summary":"go test ./cache/...","error":"exit status 1",
  "display":{"type":"shell","command":"go test ./cache/...","exit_code":1},"duration_ms":52000}]}
```
