# Terminal selection text (`terminal.view.read_selection`)

The authoritative types are `TerminalViewReadSelectionParams`, `CellPoint`, `TerminalViewReadSelectionResult` and the frame facts `OutputFrame.content_revision` / `OutputFrame.top_row` in `core/yahui-protocol/src/terminal.rs`. The design is in [architecture §11.3](../docs/01-overview/01.01-architecture.md) ("选区文字").

A rendered frame holds only the cells on screen: a line the terminal wrapped to fit its width looks the same as two lines the program wrote. Copying from the frame therefore inserts a newline at every wrap. A view whose open result says `read_selection: true` instead answers the text between two cells as the terminal holds it.

## Rows and columns

`row` counts the rows of the terminal's screen buffer from the oldest row it keeps, scrollback included. Every full frame of a rendered view carries:

- `top_row`: the row the frame's first row shows. Row `y` of the frame is row `top_row + y`. Scrolled to the bottom, `top_row` is the number of scrollback rows above the screen.
- `content_revision`: the terminal's content revision. It changes whenever the content does; scrolling the view does not change it.

`col` counts from the left edge of the terminal's content area (the frame's column).

## Request and result

```json
{"jsonrpc":"2.0","id":"req-31","method":"terminal.view.read_selection","params":{
  "view_id":"tv_k3j4h5g6f7d8s9a0q1w2e3r4t5","terminal_id":"term-1","source_epoch":"se_ab12_1",
  "anchor":{"row":120,"col":4},"cursor":{"row":122,"col":17},"content_revision":42}}
{"jsonrpc":"2.0","id":"req-31","result":{"text":"cargo test --workspace --all-features\n  ok"}}
```

- `anchor` and `cursor` are both included, in either order.
- Wrapped lines are joined with nothing in between; newlines the program wrote and empty lines stay; trailing blanks of each line are dropped; a selection that starts or ends inside a wrapped line returns only the selected cells.
- `source_epoch` is the epoch of the frames the cells came from.
- `content_revision` is optional. Given, the read is refused with `content_stale` once the content moved past that revision. Left out, the rows are read as they are now: output does not renumber existing rows; only rows dropped from the oldest end of the scrollback do.
- The read is not an input: no `seq`, nothing claimed or moved (size, focus, active tab); a hidden view may read.
- The hub routes it by the view it recorded at open, like `terminal.view.send`; any device that holds the view may read.

Refusals (business errors):

| Code | When |
| --- | --- |
| `capability_unavailable` | The view has no `read_selection`, or the native terminal stopped offering it (after a reconnect to an older server). |
| `content_stale` | The content changed since `content_revision`, or the cells are no longer in the buffer. |
| `target_stale` | The view is closed, `source_epoch` is not the current one, or the terminal left the view. |
| `native_not_ready` | The view is reconnecting, or has not drawn this terminal in the current epoch. |
| `view_not_found` | No such view on this connection. |

## Backends

| Backend | `read_selection` | How |
| --- | --- | --- |
| Herdr | when the view's ClientShell welcome lists `pane.selection.read` | `pane.selection.read {pane_id, anchor, cursor, content_revision?}` on the view's own ClientShell connection; `top_row` is `max_offset_from_bottom - offset_from_bottom` of the pane's surface scroll metrics |
| herdr-core | no (stream views) | The client's emulator holds the whole stream with its wraps and copies locally. |

## How clients use the fields

The chat page's field claims (`agent-field-claims.json`) cover the agent protocol only; these terminal fields are consumed by the native terminal surfaces.

| Field | Use |
| --- | --- |
| `TerminalViewOpenResult.read_selection` | control: whether a copy asks the source or copies the drawn text |
| `OutputFrame.top_row` | control: maps the selection's frame rows to buffer rows |
| `OutputFrame.content_revision` | control: sent back with the read |
| `TerminalViewReadSelectionResult.text` | display: what goes on the pasteboard |

## Client copy (native surfaces)

The Mac and iPhone/iPad surfaces draw rendered frames with Ghostty, pinned to the frame's grid. A copy (⌘C, Edit › Copy, the edit menu's Copy) of a local selection on a rendered view:

1. Ghostty's `read_selection` gives the selection's text and its place on the viewport: `offset_start = y·cols + x` of the first selected cell and `offset_len` up to the last selected cell (included), over the frame's `cols`. Cell `(x, y)` is `{row: top_row + y, col: x}`.
2. The surface keeps the facts (`top_row`, `content_revision`) of the frame it drew when the selection was made (the Mac: when the mouse released the selection or a binding such as select all set it; otherwise the frame drawn last) and sends that `content_revision`.
3. It asks the view when the open result says `read_selection`, the frame carried `top_row`, and the selection lies whole on screen as one linear run (the drawn text of that run is the selection's text). Otherwise it copies Ghostty's own text: a selection partly or wholly off screen, a rectangle selection, a view without the read, no frame facts.
4. Any refusal or failure (`content_stale`, `native_not_ready`, …) also copies Ghostty's text. The pasteboard is written when the answer arrives; a later copy wins over an earlier one's late answer.

