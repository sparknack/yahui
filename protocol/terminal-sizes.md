# A size per terminal (`terminal_sizes`)

A tab view is opened with one size for the whole tab area. A backend that lays the tab out itself (Herdr) sizes every pane from it. A backend whose views attach to each terminal of the tab (herdr-core, stream mode) can instead size each terminal by the size the client draws it at. A client that does not draw the tab as the backend lays it out (narrow panes stacked one per row, a pane folded to its header, a maximized pane) then gets every terminal as wide as its plate, not its share of one tab size.

## Wire

`terminal.view.open` takes each terminal's own size besides the tab area (optional; a view without the capability ignores it):

```json
{"jsonrpc":"2.0","id":"req-30","method":"terminal.view.open","params":{"machine_id":"machine-1","runtime_epoch":"run-1","tab_id":"tab-2","cols":161,"rows":11,"terminals":[{"terminal_id":"term-3","cols":120,"rows":5},{"terminal_id":"term-4","cols":120,"rows":5},{"terminal_id":"term-5","cols":40,"rows":11}],"theme":{"appearance":"dark","foreground":"#c5c8c6","background":"#1b1d22","palette":["#1d1f21","#cc6666"]}}}
```

The open result announces the capability:

```json
{"jsonrpc":"2.0","id":"req-30","result":{"view_id":"tv_q2w3e4r5t6y7u8i9o0p1a2s3d4","input_seq":"0","source_epoch":"se_ef56_1","mode":"stream","tab_id":"tab-2","terminals":[{"terminal_id":"term-3","cols":120,"rows":5},{"terminal_id":"term-4","cols":120,"rows":5},{"terminal_id":"term-5","cols":40,"rows":11}],"terminal_sizes":true}}
```

`resize` then carries each shown terminal's own size:

```json
{"jsonrpc":"2.0","id":"req-31","method":"terminal.view.send","params":{"view_id":"tv_q2w3e4r5t6y7u8i9o0p1a2s3d4","seq":"1","source_epoch":"se_ef56_1","input":{"type":"resize","cols":161,"rows":11,"terminals":[{"terminal_id":"term-3","cols":120,"rows":5},{"terminal_id":"term-5","cols":40,"rows":11}]}}}
```

In stream mode a size change the backend applied in place reaches the client in the terminal's output: an `append` with `cols`/`rows` and no bytes (bytes that follow it come at the new size):

```json
{"jsonrpc":"2.0","method":"terminal.view.event","params":{"view_id":"tv_q2w3e4r5t6y7u8i9o0p1a2s3d4","sequence":"12","source_epoch":"se_ef56_1","reset":false,"events":[{"type":"output","terminal_id":"term-3","kind":"append","data":"","cols":100,"rows":28}]}}
```

Fixtures: `core/yahui-protocol/tests/fixtures/messages/terminal_view_open.json` (`request_sized`, `response_sized`), `terminal_view_send.json` and `terminal_view_events.json` (the size change).

## Rules

- `terminals` (open and `resize`): `{terminal_id, cols, rows}`, the terminal's content area in cells as the client draws it; each inside 2..=500 × 2..=300, at most 64, each terminal named once (`invalid_params` / `invalid_input` otherwise). Terminals that are not, or no longer, in the view are skipped.
- `terminal_sizes: true` in the open result: the view sizes each terminal by the client's size for it. A terminal keeps the last size the client gave for it in this view (a pane the client folds, or hides behind a maximized one, is not listed and keeps its size). Only a terminal the client gave no size for (a new member, a pane the client has never drawn) takes its share of the backend's layout at the view's `cols`/`rows`, and follows that layout. The source never sends a size of its own for a terminal the client sized when the layout changes.
- Without `terminal_sizes` (absent: false): one size for the whole view, as before. The client does not send `terminals` in `resize`; one it sent in the open is ignored.
- Size changes in stream mode come in the terminal's output, in order with the bytes, never only as membership and never when the client sends a size, so the client's emulator changes its grid where the backend's did. Two forms:
  - A size change (`append` with `cols`/`rows`, `data` usually empty): the view's new size (the client's, or the terminal's share of a new layout when the client gave no size for it) for a terminal whose size this view leads (the client's grid is at the size the view asked for, the backend shows that size, and no new attach is asked for or on its way). The backend resizes the terminal at once, without a new paint; the size change follows every output already pushed for the terminal, so a `full` frame still on its way when the client sent the size is drawn first and cannot leave the grid at the old size. The client sets the grid to that size (its emulator reflows its lines; nothing is cleared, no reset), then feeds the frame's bytes. Bytes the program wrote at the old size before the backend resized can follow it; the program redraws for its new size.
  - A `full` frame at the new size (the backend's fresh paint): at the open, after a reconnect or an overflow, when another viewer took or gave back the size, and for the client's new size in every case the first form does not cover (including a resize that failed).
- Membership sizes are the size of each member's grid on the client (its last paint's, or the size change's since).
- A stream `full` frame starts the backend's paint of a new attach (every case of the second form above): the terminal's history (the main screen's last 2000 lines at most), then its screen, drawn at the frame's `cols`/`rows`; the source labels it with the size the paint was drawn at, never with a size read apart from it. A paint longer than one frame continues in the `append`s that follow it. A paint drawn at a size the view no longer asks for is not sent: the source attaches again at the size it wants and sends that paint, so a terminal whose layout arrives in two steps is painted once. The client takes it as a new attach: it sets its grid to the frame's size, starts its emulator from a clean state (a full reset: parser, modes, screens and the lines above the screen), and feeds the paint, so every line of the history is there once. A full-screen program's paint draws the main screen and its history, then the program's screen, so nothing of the program's screen reaches the history.
- A repaint the backend puts into the stream on its own (it fell behind, or a program's history was read by scrolling it) has no history and comes as `append` bytes: the client feeds it on top of what its emulator holds, without a reset.
- A client reports sizes only at rest: once after a layout motion or a drag has ended, never during it. When a terminal it has a size for joins the view later, it reports again.

## How the GUI uses the fields

| Field | Class | Use |
| --- | --- | --- |
| open result `terminal_sizes` | control | whether `resize` carries `terminals`, and whether a change of one terminal's size alone is reported |
| stream `output` `full` `cols`/`rows` | control | the emulator's grid, set with the frame; the emulator then starts afresh for the paint |
| stream `output` `append` `cols`/`rows` | control | the emulator's grid, set before the frame's bytes; nothing reset |
| `view` membership `cols`/`rows` (stream) | unused | the frames carry the size; membership is for other components |

`terminals` in the open and in `resize` is sent by the GUI, never received.
