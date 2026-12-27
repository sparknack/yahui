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
| `Terminal` | `launch` | present from the accepted `agent.launch` until the session is bound; for an agent started by hand that waits for its first message, present only while it is `ready` or `asking` (below); left out otherwise |
| launch | `id` | assigned by the source at acceptance |
| launch | `agent` | the launcher's `agent` |
| launch | `state` | `starting` · `asking` · `ready` · `needs_terminal` |
| launch, `ready` | `settings` | the settings the agent's input box shows now (`model`, `effort`, `mode`; the `Setting` shape of `live.settings`), read by the same status-line reader as a conversation's `live.settings` (03.03 §7.1), so the composer can show the current model and effort before any session exists; GUI: display, the chips under the message box while the conversation shows no setting of its own, model then effort then the others, read-only (nothing sets a setting before a session exists), each with its category as its id so a chip the bound conversation shows the same stays in place; the last read that found the box stands while a menu covers it; left out when the screen shows none, and in every other state |
| launch, `asking` | `ask` | a request (03.03 §6), kind `trust`, `yolo_confirm` or `update`; at least one option grants nothing (kind `decline`, `reject_once`, `reject_always`, `skip` or `cancel`), at most one has kind `decline` (ends the agent, back to the shell); an option with `in_terminal: true` is chosen only in the terminal (`launch.answer` naming it is refused `answer_in_terminal`, nothing pressed) |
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

The shell alone in the terminal's foreground makes a launch `agent_exited` (after a `decline`: removes it) only after the agent's own process was there or after the launch read the agent's own screen (it was `ready` or `asking`, or `needs_terminal` with `signed_out` or `first_run_setup`), whatever the agent's last frame still shows on the screen, and `launch.send` never types while the shell alone is there (refused `not_ready`, also with `force`).

An agent whose process never holds its record (Codex on its background server) is not bound by a probe. Its first message binds it. On a server path (the source attached to the agent's server as a client, [03.03 §2.1](../docs/03-agents/03.03-message-representation.md)): when exactly one thread turns active around the submit key of `launch.send` and its newest turn holds exactly the text sent, the terminal is bound to that thread within about a third of a second, while that turn runs, with nothing more typed (the keystroke match, a proof). Without a server path: when the agent's records show exactly one session begun after the launch line was typed, in the agent's directory, with the text sent with `launch.send` as its first user message, and still only that one two seconds after the message, the terminal is bound to it while that turn runs, with nothing typed (an inference, not a proof). With two candidates, or none once that turn is over and the terminal is still `awaiting_first_prompt`, the source runs the session check once by itself ([agent-session-verification.md](agent-session-verification.md)). The launch ends when any of them binds. No wire field changes with the way the launch is bound.

An agent the user started by hand in a terminal, recognised by its process and waiting for its first message (`chat_binding` unavailable, reason `awaiting_first_prompt`), gets a launch from the source when the terminal has none (or only a final one) and the runtime lists `launch.send`. Its screen is read as a typed launch's is, but only two states are published: `ready` (its empty input box, held for the ready hold) and `asking` (a startup ask it knows; after an answer, `starting` until the box shows). On any other screen nothing is published: no `starting`, no `needs_terminal`. `launch.send` and `launch.answer` work as for a typed launch; the records are searched from the agent process's start. The launch is removed, with no card, when the session is bound, when the agent's process ends or the shell is in front again after it, and when it offered its box or an ask and then offered nothing for 3 s with no message sent through it. The wire is the same as a typed launch's; the GUI treats both alike.

An agent process that was already running when the source started may have had turns the source never saw, so `awaiting_first_prompt` does not prove that its conversation is empty. For such a process only (its start time, from the process proof, in an earlier second than the source's start), once its adopted launch is `ready`, the terminal is idle or done and a read shows the empty input box, the source runs the adapter's session check by itself (Codex: `/status` and its panel) to recover the existing session. The check waits until the adopted launch has existed for 5 s, so that another path (for Codex, its background server) can bind the terminal first; a terminal bound by then is never typed into, and the check counts as done for the process only when it runs. This wait is inferred and tested only with a fake backend. An agent the source saw start gets no such check: the source missed none of its turns, and its first message is bound the ways above. The check uses the same write gate, fresh process proof and screen checks as `agent.verify_session`: the screen is read again right before typing, and a draft, a dialog, a menu or a running turn means nothing is typed. No user message is submitted and no session is guessed by directory. Each agent process gets this check at most once per run of the source, whether it binds or not, and also when its launch is removed (for example after offering nothing for 3 s) and adopted again. A check that bound nothing leaves the terminal unbound and does not use up the session check that may follow the first message sent through the launch. A restart of the source starts a new adoption: an agent that is still unbound is checked once again. The gate orders only Yahui's own writes: a key the user types into the terminal between that last read and `/status` is not held back; it lands in the input box before `/status`, and the submit key can send both as one message. No wire fields change.

```json
{"id": "ln_5c19a0e2", "agent": "agy", "state": "ready",
 "settings": [{"category": "model", "value": "provider/codex/gpt-6-luna:low"}]}
```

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

Codex's hook review, when hooks are new or changed. No option ends Codex: continuing without trusting is the refusal, and Review hooks is chosen in the terminal, where the hooks are reviewed one by one (03.03 §6):

```json
{"id": "ln-7", "agent": "codex", "state": "asking",
 "ask": {"id": "rq_5b0e2c", "kind": "trust", "title": "Hooks need review",
         "message": {"text": "3 hooks are new or changed.\nHooks can run outside the sandbox after you trust them."},
         "options": [{"id": "o1", "label": "Review hooks", "kind": "other", "in_terminal": true},
                     {"id": "o2", "label": "Trust all and continue", "kind": "allow_always"},
                     {"id": "o3", "label": "Continue without trusting (hooks won't run)", "kind": "skip"}]}}
```

Codex's offer to update itself before it starts. Both Skips are answered from Yahui; Update now changes the installed Codex, so it is chosen in the terminal:

```json
{"id": "ln-8", "agent": "codex", "state": "asking",
 "ask": {"id": "rq_7d3e90", "kind": "update", "title": "Update available! 0.170.0 -> 0.171.0",
         "message": {"text": "Release notes: on the project's releases page"},
         "options": [{"id": "o1", "label": "Update now (runs the install command again)", "kind": "other", "in_terminal": true},
                     {"id": "o2", "label": "Skip", "kind": "skip"},
                     {"id": "o3", "label": "Skip until next version", "kind": "skip"}]}}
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
