# Workspace groups (`groups` protocol)

User-made groups of workspaces, shown as filter buttons in the sidebar. Design, ownership and offline behaviour: [docs/01-overview/01.08-workspace-groups.md](../docs/01-overview/01.08-workspace-groups.md). Wire types: `core/yahui-protocol/src/groups.rs`.

## Protocol

A protocol of its own, `groups` version 1, negotiated in `session.hello` like `files` and `git`. The hub lists it in its hello result when it knows it, and reports it per machine in `machines.watch` `protocols` when that machine's source offers it. A machine without it cannot hold groups: the client neither watches it nor offers it as a place for new groups. A hub that does not know the protocol does not list it, and the client treats every machine reached only through that hub the same way.

Every request carries the `machine_id` of the machine that **holds** the groups (the store) and is routed by it like `catalog.get`, through any route (local, ssh bridge, a device on the hub, a device on a machine hub, the relay). The hub adds `caller.permission` as for every forwarded request.

Capabilities in the hello result, when `groups` is negotiated:

| Capability | Devices |
| --- | --- |
| `groups.watch` | every device (read and control) |
| `groups.create`, `groups.rename`, `groups.delete`, `groups.add_member`, `groups.remove_member` | control devices only |

The hub refuses the five write methods from a read device (`forbidden`); the source checks `caller.permission` again.

## Types

```jsonc
// WorkspaceGroup
{"id": "grp_4f7q2m9x0k3c8v1b6n5t2r7w9e", "name": "Release",
 "members": [{"machine_id": "mach_a", "workspace_id": "ws_7k2"},
             {"machine_id": "mach_b", "workspace_id": "ws_91c"}]}
```

- `id`: made by the client that creates the group: `grp_` and 26 lowercase Crockford base32 characters of 128 random bits. Unique within its store; a client tells groups apart by `(store machine_id, id)`.
- `name`: 1 to 64 Unicode scalar values after trimming white space, no control characters. Names need not be unique.
- `members`: a set (no duplicates), at most 1000. Order on the wire is the order of adding and has no meaning: clients show members in the sidebar's order. The source does not check the ids: a member may name a machine the store never sees.
- A store holds at most 64 groups. The order of `groups` is the order of creation; clients show groups in that order.

## Methods

| Method | Params | Result |
| --- | --- | --- |
| `groups.watch` | `{machine_id}` | `{watch_id, cache_epoch, seq: "0", revision, groups: [WorkspaceGroup]}`, then `watch.event` notifications (below) until `watch.close` or `watch.closed` |
| `groups.create` | `{machine_id, group_id, name, members?: [GroupMember]}` | `{revision}` |
| `groups.rename` | `{machine_id, group_id, name}` | `{revision}` |
| `groups.delete` | `{machine_id, group_id}` | `{revision}` |
| `groups.add_member` | `{machine_id, group_id, member: GroupMember}` | `{revision}` |
| `groups.remove_member` | `{machine_id, group_id, members: [GroupMember]}` | `{revision}` |

`GroupMember` is `{machine_id, workspace_id}`; its `machine_id` is the workspace's machine, not the store.

- **Notification.** `watch.event` (`{watch_id, cache_epoch, seq, type, data}`, as for catalogs) with `type: "groups.changed"` and data `{revision, groups}`: the complete list after every change, to every watcher of that store, through every hub. A client replaces what it holds for that store when `revision` is newer. There are no partial updates.
- **`cache_epoch`** names the store: it is made with the store, stays the same across source restarts and changes only when the store is made anew (the state store was lost). Revisions compare only within one `cache_epoch`; a snapshot of another `cache_epoch` replaces what the client holds for that store whatever its revision.
- **`revision`** is a decimal string that grows with every change of the store. A write answers the revision its change produced; the client does not change what it shows from the answer, it waits for the snapshot (as with commands: the result is read from the data).
- **Idempotent writes.** `create` of an id that exists with the same name succeeds without a change (`group_exists` if the name differs). `delete` of a missing group succeeds. `add_member` of a member already there and `remove_member` of members not there succeed. `rename` to the current name succeeds. So a write whose result is unknown can be repeated by the user without harm; the client never repeats it by itself.
- `remove_member` takes a list so "Remove Closed Workspaces" is one change.
- **Storage.** The source keeps the store in its state store (`state/groups.json`: `{epoch, revision, groups}`, 0600, written atomically), never in the cache: clearing the cache keeps it, losing the state store loses it. Writes of one store are serialized; the last write wins.

## Reason codes (`ApiError.code`)

| Code | When | `retry` |
| --- | --- | --- |
| `group_not_found` | `rename`, `add_member`, `remove_member` on a group that does not exist (deleted elsewhere) | `never` |
| `group_exists` | `create` with an existing `group_id` and another name | `never` |
| `invalid_name` | empty after trimming, longer than 64, or a control character | `user_action` |
| `resource_limit` | 64 groups in the store, or 1000 members in the group; `details.limit`: `groups` or `members`, `details.max` | `user_action` |
| `forbidden` | a write from a read device | `never` |
| `runtime_offline` | the store machine is not reachable through this hub (the client library says `no_route` when no hub reaches it) | `safe` |
| `protocol_unavailable` | the hub or the store's source does not speak `groups` | `never` |

`watch.closed {reason}` ends a watch as for catalogs: `resync_required` when the link to the source dropped (the client watches again on its new route).

## Field classes

How the clients use each wire field (AGENTS.md section 3). These types never reach the chat page, so they are not in `agent-field-claims.json`; the Swift tests named in the design document cover the display and control fields.

| Field | Class | Use |
| --- | --- | --- |
| `WorkspaceGroup.id` | control | identity of the group button, selection, target of writes |
| `WorkspaceGroup.name` | display | the group button, menus, the phone's group column |
| `WorkspaceGroup.members` | control | which workspace rows the group filter shows |
| `GroupMember.machine_id` | control | matched with the machine list and catalogs |
| `GroupMember.workspace_id` | control | matched with the machine's catalog; selects the row's workspace |
| `revision` (watch result, notification, write result) | control | a snapshot replaces the held one only when newer |
| `watch_id`, `cache_epoch`, `seq` | control | `watch.close`, matching notifications, gap detection as for catalog watches; a new `cache_epoch` replaces the held snapshot |
| `ApiError.details.limit`, `details.max` | display | the message for a full store or group |

## Example

```jsonc
→ {"jsonrpc":"2.0","id":"7","method":"groups.add_member",
   "params":{"machine_id":"mach_a","group_id":"grp_4f7q2m9x0k3c8v1b6n5t2r7w9e",
             "member":{"machine_id":"mach_b","workspace_id":"ws_91c"}}}
← {"jsonrpc":"2.0","id":"7","result":{"revision":"12"}}
← {"jsonrpc":"2.0","method":"watch.event","params":{"watch_id":"w3","cache_epoch":"c1","seq":"4","type":"groups.changed",
   "data":{"revision":"12","groups":[{"id":"grp_4f7q2m9x0k3c8v1b6n5t2r7w9e","name":"Release",
   "members":[{"machine_id":"mach_a","workspace_id":"ws_7k2"},{"machine_id":"mach_b","workspace_id":"ws_91c"}]}]}}}
```
