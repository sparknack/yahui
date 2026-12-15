# Catalog (`catalog.get`, `catalog.watch`, `catalog.patch`)

Wire fields and examples of the catalog: what runs on one machine and how it is arranged. The model, identity rules and how each backend maps to it: [02.05](../docs/02-gateway/02.05-catalog.md); watches, `seq`, `cache_epoch` and recovery: [01.01 §6](../docs/01-overview/01.01-architecture.md). Types: `core/yahui-protocol/src/catalog/` (`model.rs` for the objects, `transport.rs` for methods and patches, `state.rs` for the checks a receiver applies). The complete examples, checked by the protocol's tests, are in `core/yahui-protocol/tests/fixtures/catalog_snapshot.json` and `core/yahui-protocol/tests/fixtures/messages/catalog_patch_event.json`.

Machines are not catalog objects: they are listed by `machines.watch` (`core/yahui-protocol/src/hub.rs`). The sidebar is not on the wire either; each client computes it from the catalogs (01.01 §4).

## Conventions

- IDs are opaque strings. Every `revision` is a decimal string.
- `field?`: left out when there is no value. `T | null`: always written, `null` when there is no value.
- Each object marked *keeps unknown fields* below decodes fields it does not know into a side map and writes them back unchanged, so a newer source may add optional fields without a version change and complete-object upserts lose nothing.
- Open vocabularies decode an unknown word without error and keep it: `backend`, `freshness`, `axis`, `lifecycle`, `identified_by`, `write_gate`, `transcript_state`, status `source`, delete `entity`; `state` and `reason` of a terminal status are plain strings. A layout node's `kind` is closed: an unknown one makes the snapshot or patch undecodable, because the tab's leaves cannot be checked.

## Methods and notifications

| Method | Params | Result |
| --- | --- | --- |
| `catalog.get` | `{machine_id}` | `{cache_epoch, snapshot}`: a one-time read, never joined with a later watch |
| `catalog.watch` | `{machine_id}` | `{watch_id, cache_epoch, seq: "0", snapshot}`, then `watch.event` notifications |
| `watch.close` | `{watch_id}` | `{closed}` |

`watch.event` params are `{watch_id, cache_epoch, seq, type, data}`. A catalog watch carries `type: "catalog.patch"` (data below) and `type: "watch.closed"` (data `{reason}`, e.g. `resync_required`, `resource_limit`), after which the client watches again. Receivers ignore types they do not know.

## Snapshot

| Field | Type | Meaning |
| --- | --- | --- |
| `machine_id` | ID | the machine |
| `revision` | decimal | the catalog's revision; belongs to the machine's source, the same through any hub |
| `home?` | string | home directory of the user the source runs as (absolute); fixed for one source process, never in a patch |
| `runtimes` | Runtime[] | left out = empty |
| `workspaces` | Workspace[] | left out = empty |
| `tabs` | Tab[] | left out = empty |
| `panes` | Pane[] | left out = empty |
| `terminals` | Terminal[] | left out = empty |

A snapshot replaces everything the receiver held for that machine.

## Objects

### Runtime (keeps unknown fields)

| Field | Type | Meaning |
| --- | --- | --- |
| `id` | ID | |
| `machine_id` | ID | equals the snapshot's |
| `backend` | `herdr` · `herdr-core` | which backend; clients decide by `capabilities`, not by this |
| `session_name` | string | the backend's session |
| `epoch` | string | opaque; changes when the backend restarts; a precondition of commands and input (`preconditions.runtime_epoch`), never part of an ID |
| `revision` | decimal | |
| `freshness` | `live` · `stale` | `stale`: the backend is unreachable or its last read was invalid; the runtime's objects are its last good state |
| `observed_at` | string | RFC 3339 time the runtime's own fields last changed |
| `capabilities` | string[] | command kinds this runtime supports, some with an `:option` suffix (02.06) |
| `launchers?` | Launcher[] | agents `agent.launch` can start here; left out when none ([agent-launch.md](agent-launch.md)) |
| `backend_version?` | string | the version the backend reports of itself: Herdr's `ping`, herdr-core's `hello` (`0.9.5`); the last one while the runtime is stale; left out until reported; display only |

Launcher (keeps unknown fields): `agent` (the agent kind), `name` (display name), `yolo_args?` (what `yolo: true` adds to the command line; left out when the agent has no such mode).

### Workspace (keeps unknown fields)

| Field | Type | Meaning |
| --- | --- | --- |
| `id` | ID | |
| `runtime_id` | ID | |
| `label` | string | |
| `order` | integer | position among the runtime's workspaces, from 0 |
| `active_tab_id` | ID \| null | the backend's focused tab; display only, never the client's selection |
| `worktree` | Worktree \| null | repository facts; `null` when not in a git repository |
| `branch` | string \| null | the checkout's branch; `null` when unknown or detached |
| `worktree_group?` | WorktreeGroup | the linked-worktree group it leads or belongs to; left out when none |
| `remote_url?` | string | the repository's `origin` URL without user and password; left out when none |
| `root?` | string | the workspace's directory as its backend determines it now; left out when the backend reports none |
| `revision` | decimal | |

Worktree (keeps unknown fields): `repo_key` (canonical path of the main repository's git directory, the same for the main checkout and all its linked worktrees), `repo_name`, `checkout_path` (top of this checkout), `is_linked_worktree` (bool).

WorktreeGroup: `parent_workspace_id` (the main checkout's workspace), `member_workspace_ids` (the linked worktrees' workspaces in catalog order, the parent not included), `close_closes_group` (bool: `workspace.close` of the parent without `group` closes the members too).

### Tab (keeps unknown fields)

| Field | Type | Meaning |
| --- | --- | --- |
| `id` | ID | |
| `workspace_id` | ID | |
| `label` | string | |
| `order` | integer | position within its workspace, from 0 |
| `pane_ids` | ID[] | the layout's leaves, depth-first (`first` before `second`) |
| `layout` | Layout \| null | `null`: an empty tab, and `pane_ids` is empty |
| `zoomed_pane_id?` | ID | the pane the backend shows alone (Herdr's zoom, shared by all clients); one of `pane_ids` of a tab with at least two; left out when not zoomed or the backend has no zoom |
| `muted?` | bool | the user muted the status alerts of every terminal this tab's panes show, also of panes added later (`tab.mute`); kept by the source, not the backend; left out when false. GUI: display (the tab's `bell.slash`) and control (02.05 "Tab 与 Terminal 的静音") |
| `revision` | decimal | |

Layout: `{kind: "pane", pane_id}` or `{kind: "split", axis, ratio, first, second}`. `axis`: `horizontal` (left and right) or `vertical` (top and bottom); `ratio`: the share of `first`, in (0, 1).

### Pane (keeps unknown fields)

| Field | Type | Meaning |
| --- | --- | --- |
| `id` | ID | |
| `runtime_id`, `workspace_id`, `tab_id` | ID | its runtime, workspace and tab |
| `title` | string \| null | the pane's own name |
| `content` | object | `{kind: "terminal", terminal_id}`, or `{kind: "other", type}` for a panel without a terminal; any other `kind` is kept as it came and drawn as a placeholder |
| `revision` | decimal | |

### Terminal (keeps unknown fields)

| Field | Type | Meaning |
| --- | --- | --- |
| `id` | ID | |
| `runtime_id` | ID | |
| `lifecycle` | `live` · `finished` | |
| `parent_terminal_id` | ID \| null | the terminal that started it; `null` when none or when that terminal is on another machine |
| `cwd` | string \| null | its current directory |
| `title` | string \| null | |
| `status` | Status \| null | |
| `agent` | Agent \| null | the agent running in it |
| `active_conversation_id` | ID \| null | set while `chat_binding` is `bound` |
| `chat_binding` | ChatBinding | which conversation its agent process is bound to |
| `write_gate` | `free` · `command` · `cleaning` | the source's write gate (Yahui's commands only) |
| `transcript_state` | `ready` · `locating` · `missing` · `permission_denied` · `unsupported` | |
| `capabilities` | string[] | capability words of this terminal |
| `busy?` | bool | a process other than the terminal's own is in the foreground; left out when the backend cannot tell |
| `launch?` | Launch | an agent Yahui is starting in it, until its session is bound ([agent-launch.md](agent-launch.md)) |
| `muted?` | bool | the user muted this terminal's status alerts (`terminal.mute`, what a pane's mute sets); follows the terminal from pane to pane; kept by the source, not the backend; left out when false. Its alerts are muted when this is true or a pane showing it is in a muted tab (`CatalogState::alerts_muted`). GUI: control (02.05 "Tab 与 Terminal 的静音") |
| `revision` | decimal | |

Status (keeps unknown fields): `state` (known words `idle`, `working`, `blocked`, `done`, `error`, `unknown`; any other word is shown as `unknown` and kept), `reason` (string \| null; for `blocked`: `permission`, `question`, `auth` or another word), `source` (`backend_detected` · `program_reported` · `derived`), `observed_at`.

Agent (keeps unknown fields): `kind`, `name` (string \| null), `identified_by` (`backend` · `self_reported` · `process_proof`).

ChatBinding, tagged by `state` (03.03 §2):

- `{state: "bound", revision, token, conversation_id, agent: {kind, name?, version?}, follow, observed_at?, session_id?}`. `token` changes with every new agent process; `follow` is `launch_session`; `session_id` is the agent's own session ID, left out until known.
- `{state: "unavailable", revision, reason, remedies?}`. `reason` is an open vocabulary (03.03 §2.1); `remedies` are `{kind, command?}` in the order to try, left out when there are none.

## `catalog.patch`

| Field | Type | Meaning |
| --- | --- | --- |
| `machine_id` | ID | |
| `base_revision` | decimal | the catalog revision the patch applies to |
| `revision` | decimal | the catalog revision after it |
| `upserts` | object | `runtimes`, `workspaces`, `tabs`, `panes`, `terminals`: complete replacement objects of the entities that changed or are new; a collection left out is empty |
| `deletes` | Delete[] | `{entity, id}` with `entity`: `runtime` · `workspace` · `tab` · `pane` · `terminal`; left out = empty |

`upserts` and `deletes` may be left out. The source writes all five collections and `deletes`, empty where nothing changed. An entity that changed or is new carries the patch's `revision`; an unchanged one is not sent and keeps its own. Deletes do not cascade: a patch that removes a workspace also lists its tabs and panes.

A receiver applies a patch to a copy of its state and keeps the result only when every check passes; otherwise it keeps its last good state and watches again for a new snapshot:

- `machine_id` is the catalog's, and `base_revision` is its current revision;
- no ID twice in one collection, and nothing both upserted and deleted; a delete of an unknown `entity` word changes nothing;
- every runtime is the catalog's machine's; every workspace and terminal names an existing runtime; every tab an existing workspace; every pane an existing tab, with that tab's workspace and that workspace's runtime;
- a tab's `pane_ids` are exactly its layout's leaves in depth-first order, each once and each a pane of that tab; every pane is in its tab's `pane_ids`; every ratio is in (0, 1); `zoomed_pane_id` is one of `pane_ids` of a tab with at least two;
- a terminal pane's `terminal_id` names a terminal of the same runtime. `parent_terminal_id` is not checked.

The same checks hold for a snapshot.

## Backend fields

Fields one backend adds to the objects above (kept as unknown fields by readers that do not use them).

| Backend | Object | Field | Meaning |
| --- | --- | --- | --- |
| Herdr | Workspace, Tab, Pane | `native_id` | Herdr's own public ID (`w1`, `w1:t2`, `w1:p3`), the ID Herdr's CLI takes. Clients put the machine's name in Herdr before it to form the address Herdr's Copy Herdr Address writes (`machine-a:w1:t2:p3`, the workspace prefix dropped from the tab and pane IDs); that name is the machine's `herdr_name` in `machines.watch`, else its `label`, never a suffix a client adds to tell machines with one name apart |
| Herdr | Worktree | `repo_root` | the repository root Herdr reports |
| Herdr | Terminal | `foreground_cwd` | directory of the foreground process |
| herdr-core | Workspace | `folder` | the folder the space was made in |
| herdr-core | Workspace, Tab | `origin` | `document`: from herdr-app's layout document; `labels`: rebuilt from terminal labels |
| herdr-core | Tab | `untiled_panes` | panes not in the tiling (floating, or not the shown one of a stack): `[{floating, title, content}]`, `content` being `terminal` or the panel's type |
| herdr-core | Pane | `content_kind`, `content_name` | the document's content kind (`mod`, `tab`, `agent`, `unknown`) and a mod's name, for `other` content |
| herdr-core | Pane | `missing_terminal` | the address of a terminal the document references but the core does not list |
| herdr-core | Terminal | `remote_parent` | the parent's address when it is on another machine (`parent_terminal_id` is then `null`) |
| herdr-core | Terminal | `name`, `labels`, `foreground`, `start_cwd` | the terminal's name, its labels (`herdr.space`, `herdr.tab`, …), the foreground process's name, and the directory it started in when `cwd` differs |
| herdr-core | Terminal | `end_reason`, `exit_code`, `keep` | why it ended (for a kept live terminal: why its program was lost), its exit code, and `true` when the core replaces a lost program with a shell |
| herdr-core | Terminal | `records` | the program's other status records by ID: `{state, reason, app}` |
| herdr-core | Status | `app`, `message`, `title`, `progress` | what the program reported with its status (OSC 7501) |

## Examples

A snapshot of a machine with one Herdr runtime, one workspace and a tab of two panes:

```json
{"machine_id": "machine-a", "revision": "41", "home": "/Users/example",
 "runtimes": [{"id": "rt-1", "machine_id": "machine-a", "backend": "herdr", "session_name": "default",
   "epoch": "run-4", "revision": "40", "freshness": "live", "observed_at": "2026-12-01T09:00:00Z",
   "capabilities": ["workspace.create", "tab.create", "tab.mute", "pane.split", "pane.close", "pane.zoom",
     "terminal.mute", "terminal.view"],
   "backend_version": "0.9.5"}],
 "workspaces": [{"id": "ws-1", "runtime_id": "rt-1", "label": "app", "order": 0, "active_tab_id": "tab-1",
   "worktree": {"repo_key": "/Users/example/src/app/.git", "repo_name": "app",
     "checkout_path": "/Users/example/src/app", "is_linked_worktree": false, "repo_root": "/Users/example/src/app"},
   "branch": "main", "remote_url": "https://example.com/team/app", "root": "/Users/example/src/app",
   "revision": "38", "native_id": "w1"}],
 "tabs": [{"id": "tab-1", "workspace_id": "ws-1", "label": "main", "order": 0, "pane_ids": ["pane-1", "pane-2"],
   "layout": {"kind": "split", "axis": "horizontal", "ratio": 0.5,
     "first": {"kind": "pane", "pane_id": "pane-1"}, "second": {"kind": "pane", "pane_id": "pane-2"}},
   "revision": "41", "native_id": "w1:t1"}],
 "panes": [
   {"id": "pane-1", "runtime_id": "rt-1", "workspace_id": "ws-1", "tab_id": "tab-1", "title": null,
    "content": {"kind": "terminal", "terminal_id": "term-1"}, "revision": "38", "native_id": "w1:p1"},
   {"id": "pane-2", "runtime_id": "rt-1", "workspace_id": "ws-1", "tab_id": "tab-1", "title": "logs",
    "content": {"kind": "terminal", "terminal_id": "term-2"}, "revision": "41", "native_id": "w1:p2"}],
 "terminals": [
   {"id": "term-1", "runtime_id": "rt-1", "lifecycle": "live", "parent_terminal_id": null,
    "cwd": "/Users/example/src/app", "title": "claude",
    "status": {"state": "working", "reason": null, "source": "backend_detected", "observed_at": "2026-12-01T09:00:05Z"},
    "agent": {"kind": "claude", "name": "claude", "identified_by": "backend"},
    "active_conversation_id": "conv-1",
    "chat_binding": {"state": "bound", "revision": "3", "token": "bt-7", "conversation_id": "conv-1",
      "agent": {"kind": "claude", "name": "Claude Code"}, "follow": "launch_session",
      "observed_at": "2026-12-01T09:00:02Z", "session_id": "session-example-1"},
    "write_gate": "free", "transcript_state": "ready", "capabilities": [], "revision": "39"},
   {"id": "term-2", "runtime_id": "rt-1", "lifecycle": "live", "parent_terminal_id": null,
    "cwd": "/Users/example/src/app", "title": null,
    "status": {"state": "idle", "reason": null, "source": "backend_detected", "observed_at": "2026-12-01T08:59:00Z"},
    "agent": null, "active_conversation_id": null,
    "chat_binding": {"state": "unavailable", "revision": "0", "reason": "no_agent"},
    "write_gate": "free", "transcript_state": "unsupported", "capabilities": [], "revision": "41"}]}
```

Closing `pane-2` (its terminal ends with it):

```json
{"jsonrpc": "2.0", "method": "watch.event",
 "params": {"watch_id": "watch-1", "cache_epoch": "cache-1", "seq": "3", "type": "catalog.patch",
   "data": {"machine_id": "machine-a", "base_revision": "41", "revision": "42",
     "upserts": {"runtimes": [], "workspaces": [], "panes": [], "terminals": [],
       "tabs": [{"id": "tab-1", "workspace_id": "ws-1", "label": "main", "order": 0, "pane_ids": ["pane-1"],
         "layout": {"kind": "pane", "pane_id": "pane-1"}, "revision": "42", "native_id": "w1:t1"}]},
     "deletes": [{"entity": "pane", "id": "pane-2"}, {"entity": "terminal", "id": "term-2"}]}}}
```

Muting the tab (`tab.mute {tab_id: "tab-1", muted: true}`); the source keeps the flag and publishes the tab again:

```json
{"jsonrpc": "2.0", "method": "watch.event",
 "params": {"watch_id": "watch-1", "cache_epoch": "cache-1", "seq": "4", "type": "catalog.patch",
   "data": {"machine_id": "machine-a", "base_revision": "42", "revision": "43",
     "upserts": {"runtimes": [], "workspaces": [], "panes": [], "terminals": [],
       "tabs": [{"id": "tab-1", "workspace_id": "ws-1", "label": "main", "order": 0, "pane_ids": ["pane-1"],
         "layout": {"kind": "pane", "pane_id": "pane-1"}, "muted": true, "revision": "43", "native_id": "w1:t1"}]},
     "deletes": []}}}
```

Muting a pane (`terminal.mute {terminal_id: "term-1", muted: true}`) upserts `term-1` with `"muted": true` the same way. Unmuting writes the object again without `muted`.
