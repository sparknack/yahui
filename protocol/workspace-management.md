# Workspace management

> **Partly historical.** Written for the Go gateway (since removed). The Rust source implements the commands through `command.submit` / `command.get` / `command.resolve` (kinds such as `tab.create`, `tab.close`, `pane.split`, `worktree.list`; docs/02-gateway/02.06). Not in the Rust protocol: `agent.get`, `agent.start` (replaced by `agent.launch`: [agent-launch.md](agent-launch.md)), `tab.split`, `rpc.cancel`, `workspace.directories`, `preconditions.*` and the `*.manage` / `worktree.read` capability names.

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

`workspace.directories` is a control-authorized read advertised by capability `workspace.directories`. It completes native directory paths on exactly the requested runtime; it does not use the worktree list or inspect Git. It accepts:

```json
{"target":{"runtime_id":"runtime-public"},"runtime_epoch":"run-epoch","path":"~/Pro","limit":40,"cursor":"optional-page-cursor"}
```

Only runtime_id is accepted in target. The runtime must be live with the given epoch. `limit` defaults to 40 and must be 1 through 100. `cursor` is optional and binds to the exact runtime, epoch and input path; changing any of them requires a new first page. This read supports `rpc.cancel`.

```json
{"runtime_id":"runtime-public","runtime_epoch":"run-epoch","normalized_path":"/example/home/Pro","entries":[{"name":"Projects","path":"/example/home/Projects"}],"next_cursor":null}
```

`normalized_path` is the normalized full input prefix, not its enumerated parent. Empty path, `~` and `~/` expand to the selected runtime's home with a trailing slash. An input ending in `/` lists that directory's immediate child directories; otherwise its final component is a literal, case-sensitive name prefix within its parent. Only absolute paths and `~/` paths are accepted; lexical `.` and `..` are normalized. Entries include hidden directories and symlinks whose target is a directory, exclude ordinary files, and are ordered by name. Entry paths are absolute without a trailing slash; selecting one and appending `/` requests the next level. The query and each path are bounded by 4096 UTF-8 bytes with no control characters.

Each request reads one directory level, keeps at most limit+1 names in memory, and stops with `directory_scan_limit` if that directory contains more than 100000 entries. It never recurses. Page boundaries use the last name instead of an index, so a directory changing between pages can be refreshed from its first page; there is no directory snapshot guarantee. Response size is bounded by the page limit and path limits. `next_cursor` is always present as null or a string.

Local completion uses the selected Endpoint's trusted home. Remote completion starts a separate ephemeral helper over that Endpoint's existing trusted SSH configuration; request paths travel only in framed JSON stdin and never enter shell text. This does not widen transcript Reader roots. Missing runtime, stale epoch, permission denial, missing parent, unsupported remote helper and disconnection return explicit sanitized errors (`target_stale`, `runtime_offline`, `directory_permission_denied`, `directory_not_found`, `directory_unavailable`). A missing Python 3 helper runtime returns directory_unavailable; Gateway does not install anything or fall back to its local filesystem. Authorization and runtime identity/freshness are checked again before returning a result. Clients must also discard an old request after the user changes machine or input.
