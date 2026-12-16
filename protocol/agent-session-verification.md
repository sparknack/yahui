# Session verification without a process-owned transcript

`agent.verify_session` also accepts an unbound terminal: `target.terminal_id`
and `preconditions.runtime_epoch` are required; conversation and binding
preconditions must both be absent. The source advertises this operation using
`chat_binding.unavailable.remedies[{kind:"verify_session"}]` (control). Clients
may enable the chat toggle by this remedy, independent of the agent name.
The source captures the current foreground process identity before any keys,
uses the agent's session panel only with an empty input box, and checks that
the same runtime epoch and process remain before binding the exact session named by that panel.
A full session ID and an existing transcript are required. No daemon's loaded
thread list, newest transcript, working directory, or inherited pane ID is a
proof of which thread a TUI displays.

A panel-only binding uses internal proof `session_panel`. It stays on the
verified session. Every subsequent input operation rechecks the session panel
under the write gate, after durable dispatch and before the requested input.
A different ID marks the binding moved and refuses the input. A draft, dialog,
unreadable screen or process change refuses the operation; an uncertain key
delivery holds the existing outcome-unknown gate. Explicit Check session can
rebind. No agent configuration is changed and the daemon is not restarted.

This initial implementation requires access to the empty TUI input box for
verification. Approval dialogs must be handled in the terminal when the panel
cannot be opened safely. It does not provide passive tracking of arbitrary
TUI switches: a check explicitly selects the session to display.

The native client displays the existing `not_verified.reason` values: a panel
that did not appear (`panel_not_seen`), an incomplete ID (`session_unreadable`,
with a suggestion to widen the terminal), or an unconfirmed process/record
(`no_match`). These are distinct from a refused operation's error message.
