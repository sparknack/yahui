# ClientShell frame fixtures

Synthetic server frames (a four-byte little-endian payload length, then generation-1 bincode) that the retired Go codec was tested with; `tests/clientshell.rs` decodes them with herdr's own types. They contain no live session data.

- `welcome.frame`: generation 1, the four supported codecs, health and surface interest, the methods `client_shell.surface.set`, `pane.focus`, `tab.focus`, `workspace.focus`.
- `snapshot.frame`: boot `synthetic-boot`, revision 3, workspace `w1`, tab `w1:t1`, pane `synthetic-pane`. It omits fields herdr v0.9.5 requires, so its test is ignored (see the test).
- `surface.frame`: surface revision 10, content revision 100, one focused pane with an 8×2 viewport of sixteen blank cells.
