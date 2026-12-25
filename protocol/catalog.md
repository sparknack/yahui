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
| `workspace.shown` | `{machine_id, runtime_id, workspace_id}` | `{}`: this device shows the workspace now (below) |

### `workspace.shown`

A client sends it when the workspace becomes the one shown in a window or on the pane screen, at most once a minute per workspace; never for a preload, a peek or a background refresh. A device that may watch the machine's catalog may send it (read permission suffices); the hub routes it by `machine_id` like `worktree.list`. The source records its own clock's time as the workspace's `shown_at` in its state store (`shown.json`) and publishes it with the next patch; a time less than a minute after the one it holds changes nothing, so the catalog gains at most one patch a minute per workspace. Every runtime lists `workspace.shown` in its `capabilities`; a client does not send it to a runtime that does not (an older source). Refusals: `target_stale` (no such runtime, or its current catalog has no such workspace; retry `after_resync`), `runtime_offline` (the runtime is stale; retry `safe`). A client never retries it.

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
| `ratio_range?` | RatioRange | the ratios the runtime keeps for `layout.set_ratio` and `pane.split`'s `ratio`, when they are fewer than (0, 1); a ratio outside is `invalid_input`; left out when the runtime keeps any ratio in (0, 1); control: the GUI's drag range of a divider ([workspace-management.md](workspace-management.md#moving-a-divider)) |
| `backend_version?` | string | the version the backend reports of itself: Herdr's `ping`, herdr-core's `hello` (`0.9.5`); the last one while the runtime is stale; left out until reported; display only |

Launcher (keeps unknown fields): `agent` (the agent kind), `name` (display name), `yolo_args?` (what `yolo: true` adds to the command line; left out when the agent has no such mode).

RatioRange (keeps unknown fields): `min`, `max` (numbers, both ends kept).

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
| `shown_at?` | string | RFC 3339 time (the source's clock) a device last showed the workspace (`workspace.shown`); kept by the source, not the backend, over a restart; dropped with the workspace; left out until it is shown. GUI: control (Recent: the workspaces shown in the last 24 hours on any device, the later of this time and the device's own visit; not drawn) |
| `hue?` | integer | the workspace's own hue in degrees, 0–359: chosen by the source the first time it publishes the workspace and kept in its state store (`hues.json`) over a restart, dropped with the workspace; no action changes it; a linked worktree has its own; left out by an older source. GUI: display (the Mac sidebar's colour block in place of the folder symbol of a workspace without its own icon; the client turns the hue into the colour) |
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

Layout: `{kind: "pane", pane_id}` or `{kind: "split", axis, ratio, first, second, continues?}`. `axis`: `horizontal` (left and right) or `vertical` (top and bottom); `ratio`: the share of `first`, in (0, 1). `continues: true` (absent: false) marks a split that is the rest of its parent's row or column: the backend keeps a line of three or more parts, shown as its first part split from the rest, so a row of three is `split(a, split(b, c, continues))`. It appears only on the `second` of a split along the same axis. GUI use: control (which parts a divider drag moves, [workspace management](workspace-management.md#moving-a-divider)).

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
| `title` | string \| null | the title the program set on its terminal, a leading status glyph left out by the backend; an agent's also without the marks the agent puts in it for its own state (omp's `π` and the mark after it, a spinner frame while it works), so it does not change with every frame |
| `name?` | string | the name the backend gives the terminal (herdr-core's terminal name); left out when it gives none. A terminal's label is its title, else this name, else its agent's name, else the last component of its `cwd`. GUI: display, through the label |
| `status` | Status \| null | |
| `agent` | Agent \| null | the agent running in it |
| `active_conversation_id` | ID \| null | set while `chat_binding` is `bound` |
| `chat_binding` | ChatBinding | which conversation its agent process is bound to |
| `conversation_title?` | string | the title of the conversation `chat_binding` is bound to: its session's `info.title`, which the source keeps for every agent terminal it publishes, watched or not (02.05 "Terminal 的会话标题"); left out when none is bound, when the session has no title yet or none the source reads without the whole record, and by an older source. GUI: display (the title of the Mac sidebar's Agents row; the client's own watched or kept title when this is left out, then the terminal's `title`) |
| `write_gate` | `free` · `command` · `cleaning` | the source's write gate (Yahui's commands only) |
| `transcript_state` | `ready` · `locating` · `missing` · `permission_denied` · `unsupported` | |
| `capabilities` | string[] | capability words of this terminal |
| `busy?` | bool | a process other than the terminal's own is in the foreground; left out when the backend cannot tell |
| `launch?` | Launch | an agent Yahui is starting in it, until its session is bound ([agent-launch.md](agent-launch.md)) |
| `muted?` | bool | the user muted this terminal's status alerts (`terminal.mute`, what a pane's mute sets); follows the terminal from pane to pane; kept by the source, not the backend; left out when false. Its alerts are muted when this is true or a pane showing it is in a muted tab (`CatalogState::alerts_muted`). GUI: control (02.05 "Tab 与 Terminal 的静音") |
| `revision` | decimal | |

Status (keeps unknown fields): `state` (known words `idle`, `working`, `blocked`, `done`, `error`, `unknown`; any other word is shown as `unknown` and kept), `reason` (string \| null; for `blocked`: `permission`, `question`, `auth` or another word), `source` (`backend_detected` · `program_reported` · `derived`), `observed_at`.

`done` means an agent finished and nobody has looked at it yet, from Yahui or in the backend. A client sends `terminal.seen {terminal_id}` when a pane showing the terminal is on screen (its chat or its terminal) and the user is at that window; the terminal is then published `idle` until it reports another state, and its next `done` is unseen again. Every runtime lists `terminal.seen`. herdr-core keeps "seen" itself, in the terminal's `herdr.seen` label, shared with its other clients: its terminals are `done` while their turn is past that label, else `idle`. Herdr keeps none Yahui can write: the source keeps its own mark and publishes a marked `done` as `idle` (same `source` and `observed_at`) until the backend reports any other state; Herdr's own interface keeps its mark until it is looked at there. Details: 02.05 "Terminal 的状态", 02.06 `terminal.seen`.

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
| herdr-core | Pane | `native_id` | on a pane that shows a terminal: the terminal's own ID (`t2w`), the ID herdr-core's CLI takes (`hc read t2w`); a pane of other content has none. herdr-core has only flat terminals, so this ID alone is the pane's address on its machine. Clients put the machine's name (as for Herdr) and `/` before it to form the address from anywhere (`machine-a/t2w`); a bare ID names the terminal on the machine where it is written. Workspaces and tabs, which Yahui maps from herdr-core's layout for display, have no address |
| herdr-core | Workspace | `folder` | the folder the space was made in |
| herdr-core | Workspace, Tab | `origin` | `document`: from herdr-app's layout document; `labels`: rebuilt from terminal labels |
| herdr-core | Tab | `untiled_panes` | panes not in the tiling (floating, marked `hidden` in the document, or not the shown one of a stack): `[{floating, title, content}]`, `content` being `terminal` or the panel's type |
| herdr-core | Pane | `content_kind`, `content_name` | the document's content kind (`mod`, `tab`, `agent`, `unknown`) and a mod's name, for `other` content |
| herdr-core | Pane | `missing_terminal` | the address of a terminal the document references but the core does not list |
| herdr-core | Terminal | `remote_parent` | the parent's address when it is on another machine (`parent_terminal_id` is then `null`) |
| herdr-core | Terminal | `labels`, `foreground`, `start_cwd` | the terminal's labels (`herdr.space`, `herdr.tab`, …), the foreground process's name, and the directory it started in when `cwd` differs |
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
     "layout.set_ratio", "terminal.mute", "terminal.seen", "terminal.view"],
   "ratio_range": {"min": 0.1, "max": 0.9},
   "backend_version": "0.9.5"}],
 "workspaces": [{"id": "ws-1", "runtime_id": "rt-1", "label": "app", "order": 0, "active_tab_id": "tab-1",
   "worktree": {"repo_key": "/Users/example/src/app/.git", "repo_name": "app",
     "checkout_path": "/Users/example/src/app", "is_linked_worktree": false, "repo_root": "/Users/example/src/app"},
   "branch": "main", "remote_url": "https://example.com/team/app", "root": "/Users/example/src/app", "hue": 5,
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
    "conversation_title": "Fix the parser",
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

A source publishes every workspace with its `hue` (`"hue": 5` on `ws-1` above, from a source that keeps hues). It chooses from twelve hues spread evenly (5, 35, … 335): the one least used among the runtime's workspaces, of those the farthest round the circle from the hue of the runtime's workspace chosen just before, ties to the first in that order. So a new workspace's row differs from its neighbour's, and given the kept hues the choice is fixed.

A source publishes `conversation_title` on every bound agent terminal it has a title for (`"Fix the parser"` on `term-1` above), from the conversation's reader while one is open, else from a bounded read of the session that runs only when its file changed. When the title changes (another session in the pane, an agent that names its session later, a rename) it upserts the terminal like any other change.

Showing `ws-1` (`workspace.shown {machine_id: "machine-a", runtime_id: "rt-1", workspace_id: "ws-1"}`) upserts `ws-1` with `"shown_at": "2026-12-01T09:05:00.000Z"`; showing it again within the minute publishes nothing.

Looking at a finished terminal (`terminal.seen {terminal_id: "term-1"}` while its status is `done`) upserts `term-1` with `"status": {"state": "idle", …}`, its `source` and `observed_at` unchanged on Herdr. A `terminal.seen` on a terminal that is not `done` changes nothing.
