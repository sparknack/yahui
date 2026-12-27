# Workspace management

> **Partly historical.** Written for the Go gateway (since removed). The Rust source implements the commands through `command.submit` / `command.get` / `command.resolve` (kinds such as `tab.create`, `tab.close`, `pane.split`, `worktree.list`; docs/02-gateway/02.06). Not in the Rust protocol: `agent.get`, `agent.start` (replaced by `agent.launch`: [agent-launch.md](agent-launch.md)), `tab.split`, `rpc.cancel`, `workspace.directories`, `preconditions.*` and the `*.manage` / `worktree.read` capability names. The last section, [Moving and swapping panes](#moving-and-swapping-panes), describes the Rust source.

All writes use `command.submit` and its durable `command_id` journal. Responses are `Command` objects; `command.get` reads the original outcome. Existing authorization, runtime epoch, target revision, dispatch deadline and unknown-outcome acknowledgement rules apply. Public IDs are opaque and scoped to the selected runtime epoch. Native Herdr IDs never enter results.

`session.hello` advertises `workspace.manage`, `tab.manage`, `pane.manage`, `worktree.manage` and `agent.start` for control-authorized connections with management enabled. Read-authorized connections receive `worktree.read`.

Every request includes `preconditions.runtime_epoch`. Existing-object operations also include the current target's decimal `preconditions.revision`. Exactly one target field is allowed. Each input has the following field allowlist; omitted optional booleans are false. Focus is always false and is not a public input field.

| Kind | Target | Input |
|---|---|---|
| workspace.create | `{runtime_id}` | `{cwd?,label?}` |
| workspace.rename | `{workspace_id}` | `{label}` |
| workspace.move | `{workspace_id}` | `{insert_index}` |
| workspace.close | `{workspace_id}` | `{confirm:true,close_group?}` |
| tab.create | `{workspace_id}` | `{cwd?,label?}` |
| tab.rename | `{tab_id}` | `{label}` |
| tab.move | `{tab_id}` | `{insert_index}` |
| tab.close | `{tab_id}` | `{confirm:true}` |
| pane.split | `{pane_id}` | `{direction:"right"\|"down"}` |
| pane.close | `{pane_id}` | `{confirm:true}` |
| worktree.create | `{workspace_id}` | `{branch?,base?,path?,label?,trust_repository?}` |
| worktree.open | `{workspace_id}` | `{path?,branch?,label?,trust_repository?}` |
| worktree.remove | `{workspace_id}` | `{confirm:true,force?,trust_repository?}` |
| agent.start | `{pane_id}` | `{name,agent_kind,args?,timeout_ms?}` |

`cwd` and `path` must be absolute native paths. Omitted workspace cwd uses the runtime home. Omitted tab cwd uses Herdr's behavior for that explicit workspace. Worktree create/open use the selected workspace as the native source; open requires path or branch. Remove targets the exact linked workspace, with no client-supplied deletion path. All worktree operations call Herdr, which owns repository discovery, trust, branch validation, dirty checks and filesystem mutations. Gateway neither probes Git nor retries with force/trust.

## Tabs and panes

New/close tab use the existing `tab.create`/`tab.close` kinds and `tab.manage` capability. Tab creation requires the selected workspace revision as well as runtime epoch; tab close requires the selected tab revision. Pane split/close require `pane.manage`, exactly one public pane target, its current revision and runtime epoch. These operations apply to shell/TUI panes without requiring an agent or conversation binding. The Gateway checks authorization, runtime freshness, epoch and revision again before dispatch and shares the target terminal's input gate. Closing a tab gates all its terminals. The journal retains affected terminal keys for unknown outcomes; unrelated terminals remain available.

The only split inputs are `direction:"right"` and `direction:"down"`. Herdr `pane.split` receives the mapped `target_pane_id`, that direction and `focus:false`; cwd is omitted so Herdr inherits from that explicit pane, never a UI-focused pane. Client cwd, focus, env, ratio, shell commands, native IDs and arbitrary axis names are rejected. Right maps to Herdr Horizontal / catalog `axis:"horizontal"` (panes side by side); Down maps to Vertical / `axis:"vertical"` (panes stacked). UI labels are Split Right and Split Down. The local official schema has `pane.split`, not `tab.split`; there is no fallback or layout maintained by the Gateway.

Close confirmation must name the selected target and explain that closing terminates its terminal and can end its running agent/processes. It does not merely hide UI. Closing the last pane in a tab removes that tab; closing the last tab removes its workspace. Herdr owns the surviving layout and focus. Its implicit worktree-group `confirmation_required` is returned as a refusal; the Gateway never retries with group close or closes other workspaces. Other panes' terminal identities and processes are preserved. A client must reconfirm after target/revision changes.

Split returns the existing `ManagementResult` with the new public `pane_id` and the target's public workspace/tab IDs. Tab creation returns its new tab/root-pane hierarchy. A successful close result identifies the closed target, not a surviving selection. Clients wait for the authoritative catalog at the same runtime epoch to confirm returned IDs or removal, then select a surviving catalog object; they never invent a layout or infer absence from a transport error. External Herdr/TUI races remain outside Gateway atomicity.

On a lost response, query `command.get {command_id}` with the original ID. Do not create a new ID or retry a split/close with an unknown result. Existing `command.resolve` acknowledgement is explicit and follows catalog/external inspection; it is not evidence of execution or permission to replay. A malformed split/close response remains `outcome_unknown` with its terminal gate retained.

Move uses a zero-based `insert_index`. It does not expose move_block. Workspace group close follows Herdr's repo-key membership: a primary target closes its repo group when `close_group:true`; a linked target closes only itself. Gateway acquires every affected terminal gate and persists the terminal keys in the journal. Uncertain group outcomes retain all those gates until acknowledgement.

`agent_kind` is `claude`, `codex` or `pi`; `name` matches `[a-z][a-z0-9_-]{0,31}`. Args are a maximum of 64 strings with no control characters, bounded by the common 8 KiB management input limit. `timeout_ms` must be greater than 3000 and at most 300000; default is 30000. Agent start targets a shell pane without requiring a chat binding. Herdr validates shell availability. Gateway calls start once and observes `agent.get` on the same pane, checking terminal, name and kind until Herdr's interactive readiness is true. Initial launch_pending is not success. Allow at least timeout_ms plus 15 seconds in the client's request timeout to include transport and catalog refresh.

A successful management result is:

```json
{"submitted":true,"runtime_id":"runtime-public","runtime_epoch":"run-epoch","workspace_id":"workspace-public","tab_id":"tab-public","pane_id":"pane-public"}
```

Create and worktree open include workspace/tab/pane IDs. Agent start includes the three target hierarchy IDs. Other commands include the available target hierarchy. Worktree open additionally includes `already_open`. The IDs use the same mapping as catalog objects; clients can retain them while waiting for a catalog refresh. `submitted` for agent start means native readiness was observed; chat binding can arrive later.

Use separate command IDs for create and start. Preserve the successfully created shell workspace when start fails. `agent_pane_busy` and other explicit pre-start Herdr rejections indicate that start was refused. `agent_not_ready`, `agent_start_timeout`, `agent_start_failed`, `agent_name_lost` and `agent_kind_mismatch` can follow an accepted start, so they must not trigger automatic retry. A lost delivery or startup observation becomes `outcome_unknown`; read the original command and inspect catalog state before acknowledgement, never resend it with a new ID. The public catalog has no authoritative shell-ready field.

`worktree.list` is a read-authorized RPC outside the command journal:

```json
{"target":{"workspace_id":"workspace-public"},"preconditions":{"runtime_epoch":"run-epoch","revision":"7"},"trust_repository":false}
```

It returns:

```json
{"runtime_id":"runtime-public","runtime_epoch":"run-epoch","source":{"repo_key":"repo-key","repo_name":"example","repo_root":"/example/repo","source_checkout_path":"/example/repo","source_workspace_id":"workspace-public"},"worktrees":[{"path":"/example/worktree","branch":"feature","is_bare":false,"is_detached":false,"is_prunable":false,"is_linked_worktree":true,"open_workspace_id":"workspace-other-public","label":"feature"}]}
```

`branch`, `source_workspace_id` and `open_workspace_id` are optional. Workspace IDs in this response are public IDs. Herdr error codes are preserved with a generic message; source paths and metadata appear only in the requested list result, never in error diagnostics.

## Directory path completion

The folder lists of path fields are `files.list` in a link scope without an origin: [01.04 Path inputs](../docs/01-overview/01.04-files.md#path-inputs).

## Moving and swapping panes

`pane.move` and `pane.swap` are management commands (`command.submit`, docs/02-gateway/02.06-management-commands.md). Inputs:

```json
{"kind": "pane.move", "input": {"pane_id": "pane-1", "destination": {"tab_id": "tab-2", "beside_pane_id": "pane-3", "direction": "left"}}}
{"kind": "pane.swap", "input": {"pane_id": "pane-1", "with_pane_id": "pane-4"}}
```

`direction` is `right`, `down`, `left` or `up` (default `right`): the side of `beside_pane_id` the moved pane lands on. The other destinations are `{"tab_id"}` (the backend places the pane), `{"new_tab_in": workspace_id}` and `{"new_workspace": true}`. `pane.split` takes `right` and `down` only; `left` and `up` there are `invalid_input`.

Whether a runtime accepts a destination in another workspace of the same runtime (`pane.move:other_workspace`: a tab there, beside one of its panes, or a new tab there; the result's `pane_id` is the pane's ID in its new place, which may differ from the old one), in the pane's own tab, `left`/`up`, and a swap across tabs is in `Runtime.capabilities`. Both backends list `pane.move:other_workspace`; herdr-core lists the direct entries, Herdr the composed ones (carried out by several Herdr commands):

```json
["pane.move", "pane.move:other_workspace", "pane.move:same_tab", "pane.move:left_up", "pane.swap", "pane.swap:cross_tab"]
["pane.move", "pane.move:other_workspace", "pane.move:composed_left_up", "pane.move:composed_same_tab", "pane.move:composed_same_tab_left_up", "pane.swap"]
```

The backend checks these entries when it runs the command (whether two panes share a tab depends on the catalog); what it does not accept is `command_not_supported` with the reason in the message. The meaning of each entry and which drops a client may offer: 02.06 "Pane 的移动和交换".

A composed move that stops after it has moved the pane fails with `layout_conflict` and `details.placed`: `right` or `down` (beside the target on that side; the swap did not happen), `own_tab` (back in its own tab, where the runtime placed it), `new_tab` (alone in a new tab of its workspace). GUI use: display (the GUI tells the user where the pane was left). The error carries no IDs; the catalog shows where the pane is. A step sent but not answered ends the command with `outcome_unknown`.

## Moving a divider

`layout.set_ratio` moves the divider of one split of the catalog layout; `path` leads from the root to that split, `ratio` is the new share of its `first`:

```json
{"kind": "layout.set_ratio", "input": {"tab_id": "tab-3", "path": [], "ratio": 0.4}}
```

Which parts change depends on the split's `second`. Without `continues` (a split of two parts, or a `second` that is a container of its own), `second` changes as a whole and the splits inside it keep their ratios. With `second.continues` (a row or column of three or more), only the two parts beside the divider change: `first` and `second.first`, their sum kept; the parts after them keep their sizes, so `second.ratio` changes with it. A row of three panes at 0.25, 0.25, 0.5, and the same row after the command above (only the first two panes changed):

```json
{"kind": "split", "axis": "horizontal", "ratio": 0.25, "first": {"kind": "pane", "pane_id": "pane-5"},
 "second": {"kind": "split", "axis": "horizontal", "ratio": 0.333, "continues": true,
            "first": {"kind": "pane", "pane_id": "pane-6"}, "second": {"kind": "pane", "pane_id": "pane-7"}}}
{"kind": "split", "axis": "horizontal", "ratio": 0.4, "first": {"kind": "pane", "pane_id": "pane-5"},
 "second": {"kind": "split", "axis": "horizontal", "ratio": 0.167, "continues": true,
            "first": {"kind": "pane", "pane_id": "pane-6"}, "second": {"kind": "pane", "pane_id": "pane-7"}}}
```

A `ratio` that leaves `second.first` nothing is `invalid_input`. The catalog has no pixel sizes, so the smallest size a part may be dragged to is the client's (the Apple client keeps 24 pt on each side of the divider). herdr-core marks `continues` (its document keeps rows and columns of any length); Herdr's layout is a binary tree and never does.

A runtime that keeps fewer ratios than (0, 1) says which in `Runtime.ratio_range` (both ends kept); a `ratio` outside it, here or in `pane.split`, is `invalid_input` instead of being moved to the nearest end. Left out, any ratio in (0, 1) is kept. Herdr keeps 0.1 to 0.9; herdr-core leaves it out:

```json
{"id": "rt-1", "backend": "herdr", "capabilities": ["layout.set_ratio"], "ratio_range": {"min": 0.1, "max": 0.9}}
```

`ratio_range`: control (a divider is dragged only inside it: the drag range is the tighter of the client's own minimum and this range, for the preview, the snap points, a double click and the sizes shown while dragging; where no ratio is inside both, the divider does not move).

## Placing an unplaced terminal

An unplaced terminal (a catalog terminal in no pane) goes into a pane with `pane.split` beside a pane, or with `tab.create` into a new tab at the end of a workspace, its first and only pane:

```json
{"kind": "pane.split", "input": {"pane_id": "pane-1", "direction": "down", "terminal": {"terminal_id": "term-5"}}}
{"kind": "tab.create", "input": {"workspace_id": "ws-1", "terminal_id": "term-5", "label": "logs"}}
```

`tab.create` with `terminal_id` takes no `folder` (`invalid_input`). Results: `{"pane_id": "pane-9", "terminal_id": "term-5"}` and `{"tab_id": "tab-4", "pane_id": "pane-9", "terminal_id": "term-5"}`; `terminal_id` is the given terminal. A terminal that is in a pane or has finished is `invalid_input`; one no longer in the catalog is refused as any stale target.

A runtime that can do this lists the option entries `pane.split:existing` and `tab.create:existing` beside `pane.split` and `tab.create` in `Runtime.capabilities` (herdr-core while its layout document is understood or missing). Herdr has no unplaced terminals and lists neither. `terminal_id`: control (the GUI sends the terminal of the row the user acted on and offers the actions only where the entry is listed).

A view of one terminal, placed or not, needs no command: `terminal.view.open` with `terminal_id` instead of `tab_id` (docs/01-overview/01.01-architecture.md §11). Its one member is that terminal at the view's `cols` × `rows`; no layout changes, and the result has no `tab_id` while the terminal is in no pane:

```json
{"jsonrpc":"2.0","id":"req-40","method":"terminal.view.open","params":{"machine_id":"machine-1","runtime_epoch":"run-1","terminal_id":"term-5","cols":100,"rows":30,"theme":{"appearance":"light","foreground":"#24292f","background":"#ffffff"}}}
{"jsonrpc":"2.0","id":"req-40","result":{"view_id":"tv_a1s2d3f4g5h6j7k8l9z0x1c2v3b4","input_seq":"0","source_epoch":"se_ef56_1","mode":"stream","terminals":[{"terminal_id":"term-5","cols":100,"rows":30}]}}
```
