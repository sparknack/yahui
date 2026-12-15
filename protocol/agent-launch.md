# Agent launch (`agent.launch`, `Terminal.launch`, `Runtime.launchers`)

Wire fields and examples for starting an agent in a terminal's shell. Design and GUI use: [03.03 §2.2](../docs/03-agents/03.03-message-representation.md); the commands among the management commands: [02.06 "Agent 启动"](../docs/02-gateway/02.06-management-commands.md). Types: `core/yahui-protocol/src/agent/launch.rs` (`TerminalLaunch`, `LaunchState`, `LaunchReason`, `LaunchRefusal`), `catalog/model.rs` (`Runtime.launchers`, `Launcher`, `Terminal.launch`) and `command.rs` (`AgentLaunch`, `LaunchAnswer`, `LaunchSend`). The complete examples, checked by the protocol's tests, are in `core/yahui-protocol/tests/fixtures/agent/launch.json`.

## Fields

| Where | Field | Values |
| --- | --- | --- |
| `Runtime` | `launchers[]` | the agents this runtime can start (installed on the machine); left out when none |
| launcher | `agent` | the agent kind (`Terminal.agent.kind` once it runs) |
| launcher | `name` | display name |
| launcher | `yolo_args` | arguments `yolo: true` adds to the command line, as typed; left out when the agent has no such mode |
| `Runtime` | `capabilities` | `agent.launch`, `launch.answer`, `launch.send`, listed together |
| `Terminal` | `launch` | present from the accepted `agent.launch` until the session is bound; left out otherwise |
| launch | `id` | assigned by the source at acceptance |
| launch | `agent` | the launcher's `agent` |
| launch | `state` | `starting` · `asking` · `ready` · `needs_terminal` |
| launch, `asking` | `ask` | a request (03.03 §6), kind `trust` or `yolo_confirm`; at least one option grants nothing (kind `decline`, `reject_once`, `reject_always`, `skip` or `cancel`), at most one has kind `decline` (ends the agent, back to the shell) |
| launch, `needs_terminal` | `reason` | `signed_out` · `first_run_setup` · `screen_unknown` · `launch_timeout` · `command_not_found` (final) · `agent_exited` (final) |
| launch, `needs_terminal` | `detail` | optional: the screen's most prominent line, at most 200 characters |
| launch, `needs_terminal` | `overridable` | `true`: a waiting message may be sent anyway (`launch.send` with `force`); only with `screen_unknown` or `launch_timeout`; left out when false |
| launch, `needs_terminal` | `diagnosis` | optional, with `screen_unknown`: `{screen_shape, agent_version?}`, the screen's structure without its text and the agent's version (03.03 §9 "Send anyway") |

## Commands

`command.submit` with target `{runtime_id}` and `preconditions.runtime_epoch`, as every management command.

| `kind` | `input` | `result` |
| --- | --- | --- |
| `agent.launch` | `terminal_id`, `agent`, `yolo` (left out when false) | `{}` |
| `launch.answer` | `terminal_id`, `launch_id`, `request_id`, `option_id` | `{outcome: "sent", confirmed}`, as `request.answer` |
| `launch.send` | `terminal_id`, `launch_id`, `text`, `force` (left out when false: send anyway, 03.03 §9) | `{}` |

Refusals (`state: failed`, nothing typed, the word in `error.details.reason`):

| `reason` | `code` | Commands |
| --- | --- | --- |
| `terminal_busy` | `capability_unavailable` | `agent.launch` |
| `agent_unknown` | `command_not_supported` | `agent.launch` |
| `yolo_unsupported` | `command_not_supported` | `agent.launch` |
| `launch_active` | `capability_unavailable` | `agent.launch` |
| `launch_ended` | `target_stale` | `launch.answer`, `launch.send` |

`launch.answer` also refuses with the words of `request.answer`, `launch.send` with those of `prompt.submit` (03.03 §7.3, §9), with `error.details.overridable` and `error.details.diagnosis` as there.

## Examples

A runtime that can start Claude Code (with a YOLO mode) and pi (without):

```json
{"id": "rt-1", "machine_id": "machine-a", "backend": "herdr", "session_name": "default", "epoch": "run-4",
 "revision": "12", "freshness": "live", "observed_at": "2026-12-01T09:00:00Z",
 "capabilities": ["workspace.create", "tab.create", "pane.split", "agent.launch", "launch.answer", "launch.send"],
 "launchers": [
   {"agent": "claude", "name": "Claude Code", "yolo_args": ["--dangerously-skip-permissions"]},
   {"agent": "pi", "name": "pi"}
 ]}
```

The new tab's terminal is created, then the agent is started in it:

```json
{"jsonrpc": "2.0", "id": 31, "method": "command.submit", "params": {
  "machine_id": "machine-a", "command_id": "cmd-4f1c", "kind": "agent.launch",
  "target": {"runtime_id": "rt-1"}, "preconditions": {"runtime_epoch": "run-4"},
  "input": {"terminal_id": "term-3", "agent": "claude", "yolo": true}}}
```

`Terminal.launch` as it moves (the other terminal fields left out here):

```json
{"id": "ln-1", "agent": "claude", "state": "starting"}
```

```json
{"id": "ln-1", "agent": "claude", "state": "asking",
 "ask": {"id": "rq_8f2a61", "kind": "trust", "title": "Accessing workspace",
         "message": {"text": "The agent will read, edit and run files in this folder."},
         "subject": {"paths": ["/Users/example/src/app"]},
         "options": [{"id": "o1", "label": "No, exit", "kind": "decline"},
                     {"id": "o2", "label": "Yes, I trust this folder", "kind": "allow_always"}]}}
```

Codex's folder trust ends Codex with the quit key its key legend names (`⌃c quit`); the option's id is the key's name. An agent whose trust dialog has no way back to the shell gets one from the source (id `exit`: pi).

```json
{"id": "ln-2", "agent": "codex", "state": "asking",
 "ask": {"id": "rq_c41d07", "kind": "trust", "title": "Folder access",
         "message": {"text": "Trust this folder? Codex can read, edit, and run files here, subject to your permission settings."},
         "subject": {"paths": ["/Users/example/src/app"]},
         "options": [{"id": "o1", "label": "Trust and continue", "kind": "allow_always"},
                     {"id": "ctrl+c", "label": "Quit", "kind": "decline"}]}}
```

Codex's hook review, when hooks are new or changed. No option ends Codex: continuing without trusting is the refusal, and Review hooks opens Codex's hooks panel, which the bound conversation then shows as its request (03.03 §6):

```json
{"id": "ln-7", "agent": "codex", "state": "asking",
 "ask": {"id": "rq_5b0e2c", "kind": "trust", "title": "Hooks need review",
         "message": {"text": "3 hooks are new or changed.\nHooks can run outside the sandbox after you trust them."},
         "options": [{"id": "o1", "label": "Review hooks", "kind": "open"},
                     {"id": "o2", "label": "Trust all and continue", "kind": "allow_always"},
                     {"id": "o3", "label": "Continue without trusting (hooks won't run)", "kind": "skip"}]}}
```

The answer, and a message for an agent that is up but has no session yet:

```json
{"kind": "launch.answer", "input": {"terminal_id": "term-3", "launch_id": "ln-1", "request_id": "rq_8f2a61", "option_id": "o2"}}
```

```json
{"kind": "launch.send", "input": {"terminal_id": "term-3", "launch_id": "ln-1", "text": "Summarise the README"}}
```

```json
{"id": "ln-3", "agent": "pi", "state": "ready"}
```

```json
{"id": "ln-4", "agent": "claude", "state": "needs_terminal", "reason": "signed_out", "detail": "Select login method:"}
```

```json
{"id": "ln-5", "agent": "claude", "state": "needs_terminal", "reason": "command_not_found", "detail": "zsh: command not found: claude"}
```

A screen the launch reader does not recognise, and the message sent anyway:

```json
{"id": "ln-6", "agent": "codex", "state": "needs_terminal", "reason": "screen_unknown", "overridable": true,
 "diagnosis": {"screen_shape": "text(bold) / blank / rule(─,full) / prompt(›,bold, faint text) / rule(─,full) / hints", "agent_version": "0.174.0"}}
```

```json
{"kind": "launch.send", "input": {"terminal_id": "term-3", "launch_id": "ln-6", "text": "Summarise the README", "force": true}}
```

A refused launch:

```json
{"id": "cmd-7", "kind": "agent.launch", "state": "failed",
 "created_at": "2026-12-01T09:00:00Z", "dispatch_deadline": "2026-12-01T09:00:10Z", "updated_at": "2026-12-01T09:00:10Z",
 "target": {"runtime_id": "rt-1", "terminal_id": "term-3"}, "result": null,
 "error": {"code": "capability_unavailable", "message": "The terminal does not show an idle shell", "retry": "user_action", "details": {"reason": "terminal_busy"}}}
```
