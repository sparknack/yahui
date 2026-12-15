# Test Run data

Test Run is a developer window of the Mac app. It plays a recorded agent
conversation into a fake terminal and lets the real stack render it: the
agent's own on-disk records go through the real reader (`yahui-agents`), the
source, the hub and the real chat page. A UI action in that window goes
through the real adapter, which types keys and text into the fake terminal;
the recording reacts to them like the agent would.

- `matrix.json`: every message type per agent (ids, names, badges, the
  Yahui column), a hand-written list grouped by agent, plus cross-agent
  groups for events and TUI operations. The Test Run menu
  (agent ▸ message type) is generated from it.
- `coverage/<group>.json`: what Test Run shows for each type of that group:
  `{"claude-12": {"result": "renders", "note": "…"}}`.
  - `renders`: a recording shows it and Yahui renders it;
  - `unsupported`: a recording shows it and Yahui shows it as unsupported
    (an `unsupported` item, a generic row, a card that sends the user to the
    terminal);
  - `na`: the agent has no such thing, or it never reaches records or screen
    (the note says why);
  - `not_done`: possible but not recorded (the note says why).
- `recordings/<id>.json`: the recordings. `recordings/<agent>.json` (id =
  agent) is the agent's main conversation; others are standalone scenarios
  for types that cannot fit into it.
- `screens/<agent>/*.txt|*.ansi`: terminal screens the recordings name.
- `expected/<id>.txt`: the conversation the reader makes of each recording
  (whole timeline and every path); `core/yahui-testrun/tests/recordings.rs`
  compares against it.

Everything here is invented: no real session content, names, hosts or
paths. Paths in records use `/Users/example/...`.

## A recording

A recording is one agent's conversation as the agent itself leaves it. The
**timeline** is the recorded path: points in the order the agent wrote
them. Each point appends records to the agent's files (or rows to
opencode's database), and may set the terminal's screen and status.

```json
{
  "id": "claude", "agent": "claude", "name": "…", "about": "…", "shapes": "where the shapes come from",
  "terminal": {"argv": ["claude"], "title": "Claude Code", "cwd": "demo", "report": {"file": "main"}},
  "files": {"main": {"path": ".claude/projects/-demo/<uuid>.jsonl",
                     "base": {"sessionId": "…", "cwd": "/Users/example/demo"},
                     "chain": {"id": "uuid", "parent": "parentUuid"},
                     "clock": {"field": "timestamp", "format": "iso_ms"}}},
  "screens": {"idle": {"file": "screens/claude/idle.txt"}, "q-1": {"lines": ["…"]}},
  "start": "2026-11-20T09:00:00.000Z",
  "initial": {"screen": "idle", "status": "idle"},
  "timeline": [ …points… ],
  "nodes": { "id": …off-path node… },
  "unscripted": ["free-user", "free-reply"],
  "paths": [ …interaction walks the tests take… ]
}
```

- `terminal.report`: the session the agent's integration reports to the
  backend: `{"file": "main"}` (the absolute path of that file) or
  `{"id": "<session id>"}` (opencode, with `db`).
- `files`: paths are relative to the test home (it is `$HOME` of the source
  that reads them). `base` fields go into every JSON record of that file
  (the record's own fields win). `chain` fills the parent field of a record
  that has the id field and no parent field with the previous record's id
  in that file. `clock` fills a missing timestamp field with the
  recording's clock (`iso_ms`, `iso`, `epoch_ms`, `epoch_s`); the clock
  starts at `start` and advances by each point's `gap_ms` (default 700).
  `times` lists JSON pointers to times the records hold themselves (epoch
  seconds, epoch milliseconds or RFC 3339, as written), for example a
  usage limit's reset time: they move with the clock in the Test Run
  window (below).
- `db` (opencode): `{"path", "schema", "session", "times"}`; points write
  `sql` operations (see `core/yahui-testrun/src/sink.rs`): `session`,
  `message`, `part`, `update_session`, `delete_message`, `inbox` (a
  message opencode holds while a step runs), `delete_inbox`. `times` are JSON
  pointers into those operations (`/message/data/time/created`), as a
  file's `times`.
- `screens`: `{"file": "screens/…"}` (relative to this folder),
  `{"fixture": "<agent>/<name>.txt"}` (the adapter's captured fixtures under
  `core/yahui-agents/tests/fixtures/screens`), `{"lines": [...]}`,
  `{"text": "…"}` or a plain string. ANSI is kept when the text holds
  escapes. Screens are built into the binary.

### Points and nodes

```json
{"id": "edit", "kind": "permission request", "covers": ["claude-25"], "needs": ["ask-answer"],
 "gap_ms": 900, "records": [ … ], "write": [{"file": "sub", "records": [ … ]}], "sql": [ … ],
 "screen": "working", "status": "blocked", "wait": true, "hint": "Allow or deny the edit",
 "dialog": {"screens": ["perm-1", "perm-2", "perm-3"], "selected": 0, "horizontal": false},
 "on": [ …rules… ]}
```

- `kind`: the message type in words (the window's timeline shows it).
- `covers`: matrix ids this point demonstrates. The menu jumps to the first
  point that covers a type (the player is put after it, everything before
  it already read). A type only an off-path node covers is reached from the
  point whose rules lead there.
- `needs`: earlier points this one depends on (its prerequisites). The
  timeline is ordered so that they come first.
- `records`: lines for the `main` file (objects are merged with `base`;
  strings are written as they are, for malformed or raw lines).
- `status`: `idle`, `working`, `blocked` or `done` (the terminal's agent
  status). `title`: the terminal's title from here on (a reset shows
  `terminal.title` until a point sets another).
- `dialog`: one screen per option, the option selected on each. Up/down
  (left/right when `horizontal`) move the selection; Enter answers with
  the selected option. Every dialog screen must read as a dialog with that
  option selected by the agent's screen reader. A question form's screens
  go in ↑/↓ order: Claude Code's "Next" / "Submit" row under a
  several-choices question's options (after the write-in row) is one of
  them.
- `wait`: playback stops here until the user acts (or steps on).
- Templates in node records: `{{text}}` (the message that arrived; in a
  record given as a raw string it is JSON-escaped), `{{n}}` (messages so
  far, for ids that must not repeat; nodes played by a key or an answer
  share the number of the message before them; a string that is exactly
  `{{n:int}}` becomes that number), `{{answer}}` (the chosen option,
  1-based).
- In the Test Run window the recording plays now: after a seek the point
  sought is stamped with the wall clock (the points before it keep their
  gaps), every node played after it no earlier than the wall clock, and
  the times records hold (the clock field when a record writes its own,
  the file's `times`, the database's `times`) move by as much, so a time
  stays as far from its record as recorded (a reader judges a turn's
  duration or a reset time against the wall clock). Every time a record
  holds must be one of those (`every_recorded_time_moves_with_the_clock`);
  raw lines are written as they are. The tests keep the recorded clock,
  and the readers there judge times against it (`clock_at` in
  `core/yahui-testrun/tests/recordings.rs`), so what they make of a
  recording does not depend on when the tests run.

### Rules

```json
{"match": {"answer": 2}, "play": ["edit-denied"], "then": "continue", "note": "deny"}
```

- `match`: `answer` (Enter on option n of the dialog, 0-based), `key`
  (`esc`, `ctrl+c`, `tab`, …; with `selected`: only while the dialog's
  screen n shows, e.g. Space ticking the option under the cursor),
  `prompt` (exact text, `*` for any), `contains` (case-insensitive), `any`.
  All given fields must match.
- `play`: off-path nodes, in order. A node with `wait` takes over: its own
  rules decide what happens next (a scenario can go several rounds).
- `then`: `continue` (default: the timeline goes on after the current
  point), `stay` (back at this point: its screen and rules again), or a
  later point's id (the timeline goes on from there; the points between are
  skipped).
- The rules of the last point (or node) that has rules or a dialog apply
  until a point leaves the agent idle. A prompt no rule takes, while no
  dialog shows, plays `unscripted` (an answer to an unscripted message);
  anything else is ignored and logged.
- The recorded path continues when the user's action matches it: give the
  recorded answer a rule without `play` (it just continues).

### Paths (tests)

```json
{"name": "permission: deny, retry, approve", "from": "edit", "off": false, "steps": [
  {"do": {"answer": 2}, "reaction": "rule", "at": "edit-denied", "waiting": true, "screen": "input_empty"},
  {"do": {"send": "Use a doc comment"}, "reaction": "rule", "at": "edit-retry", "screen": "dialog"},
  {"do": {"answer": 0}, "reaction": "rule", "at": "edit-retry-ok"},
  {"do": "run", "at": "final", "shows": ["The CLI now takes -v"]}]}
```

The test seeks to the point after `from`, then types each action as the
adapter does: `answer` reads the screen with the agent's screen reader and
presses the arrows `answer_steps` computes, then Enter; `answers` (one
answer per question of a question form, in one action: `0` for option n,
`{"options": [0, 2], "text": "…"}` for several options or typed text)
presses the keys and pastes the text the adapter's walk gives
(`screen::pages::FormWalk`), each screen read and checked first, plays on
once where the walk waits for the next page, and types nothing more where
it stops (the recordings have no screens for typed text: a paste on a
dialog is ignored); `send` pastes and
presses the agent's submit key; `stop` presses its stop key; `key`, `paste`;
`run` plays on until the recording waits or ends. After each step the
played nodes run; `reaction` (`moved`, `rule`, `unscripted`, `ignored`),
`at` (the last applied node), `waiting`, `screen` (`ScreenState::word`) and
`shows` (text in the conversation) are checked. Every interactive part has
its full path and at least one path with `"off": true` (a wrong or
unexpected input).

## The window

The window draws the test shell exactly as the app's own window: nothing of
Test Run's is drawn in it, so a capture of that window is a screenshot of the
app. Its controls are a panel under it, as wide as it (a child window that
moves, hides and closes with it, moved up over the window's bottom edge when
the screen has no room below, and never key, so the window keeps the
keyboard). The controls run `yahui-gateway testrun ctl` methods; the Test Run
menu (shown while the window is key) has the playback ones with their keys.

- Restart; Step Back (⌘[, `back`); Step (⌘], `step`); Play / Pause (⌘.).
  Arrows and Space stay with the focused terminal or composer; ⌘← / ⌘→ are
  their line jumps.
- Step Back seeks: to the point before, or, after the playback left the
  recorded path (a rule that plays nodes, an unscripted message), to the
  point where it left. The state's `back_to` says where (absent at the
  start: the button is disabled).
- The timeline hangs a fork under each point for each of its rules that
  plays nodes (the state's `timeline[i].branches`: `rule`, `note`, `match`,
  `takes`), labelled with the rule's `note` (else its match). A click on a
  fork `take`s it: the player seeks to after the point and fires that rule
  as if the user had made that choice (the log shows the input). A rule
  that matches the user's own message (`prompt: "*"`, `any`) is not taken:
  the click seeks to the point and the fork's help says to send a message.
- While the playback is on a branch the state's `fork` (`point`, `rule`)
  names it: that fork is drawn larger, and the position reads
  `12 / 129 · ask: the long form only`.

## Tests

```
cd core
CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 cargo test -p yahui-testrun
YAHUI_TESTRUN_BLESS=1 … cargo test -p yahui-testrun --test recordings   # rewrite expected/, then review the diff
YAHUI_TESTRUN_ONLY=codex … cargo test -p yahui-testrun                      # one agent's recordings and matrix group
```

- well formed (ids, references, prerequisites before their points);
- matrix and coverage agree with the recordings;
- dialog screens read as dialogs with the right selection; idle screens
  read as an empty input box;
- replaying to point k gives the same protocol state as reading the first k
  points once and as a reader that followed the playback; seeking back and
  forward again gives the same state; stepping back (from a point, from
  each branch taken, from an unscripted message) leaves what seeking there
  leaves;
- every path reacts as written; the conversations match `expected/`.
