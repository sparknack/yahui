# Embedding a host-fed GhosttyKit surface

What the Yahui app does to show one terminal pane with the patched
GhosttyKit. Upstream paths are under
`macos/Sources/` in the pinned Ghostty; they are the reference for each step,
not code we copy wholesale. Yahui's implementation of all of this is
`apple/Packages/YahuiApp/Sources/TerminalKit` (`GhosttyRuntime`,
`TerminalSurfaceView`), exercised by `TerminalKitTests` and the app.

## Pieces

```mermaid
flowchart LR
    subgraph App["Yahui app (main thread)"]
      GA["GhosttyRuntime<br/>one ghostty_app_t"]
      TV["TerminalSurfaceView: NSView<br/>NSTextInputClient"]
      SH["SwiftUI pane<br/>letterbox, material"]
    end
    subgraph Lib["Rust client library"]
      VIEW["terminal view<br/>full / append frames"]
    end
    Q["per-surface serial queue"]
    G["GhosttyKit surface<br/>termio manual, renderer"]
    SH --> TV
    TV -- "keys, mouse, size, focus, scale" --> G
    VIEW -- "frames" --> Q -- "feed, reset_terminal, set_grid" --> G
    G -- "io_write_cb(input / reply)" --> VIEW
    G -- "action_cb, wakeup_cb" --> GA
```

## Start-up and one surface

```mermaid
sequenceDiagram
    participant A as App start
    participant V as TerminalSurfaceView
    participant Q as Surface queue
    participant G as GhosttyKit
    A->>G: ghostty_init(argc, argv)
    A->>G: ghostty_config_new, load_file(Yahui config), finalize
    A->>G: ghostty_app_new(runtime callbacks, config)
    V->>G: ghostty_surface_config_new()<br/>platform = NSView, scale_factor,<br/>io_mode = MANUAL, io_write_cb, io_userdata
    V->>G: ghostty_surface_new(app, &cfg)
    V->>G: set_content_scale, set_size(pixels), set_focus, set_display_id
    Q->>G: ghostty_surface_set_grid(cols, rows)
    Q->>G: ghostty_surface_reset_terminal (before each full frame)
    Q->>G: ghostty_surface_feed(bytes)
    G-->>Q: io_write_cb(REPLY, ...) while parsing
    V->>G: ghostty_surface_key / text / preedit / mouse_*
    G-->>V: io_write_cb(INPUT, ...) from the termio thread
    V->>Q: stop feeding
    V->>G: ghostty_surface_free
```

| Step | C calls | Upstream reference |
| --- | --- | --- |
| Process init, once | `ghostty_init` | `App/main.swift` |
| Config | `ghostty_config_new`, `ghostty_config_load_file` (our file only, not `load_default_files` or CLI args), `ghostty_config_finalize`, `ghostty_config_get` for values the view needs | `Ghostty/Ghostty.Config.swift` |
| App | `ghostty_app_new` with `wakeup_cb` (dispatch `ghostty_app_tick` to main), `action_cb`, clipboard callbacks, `close_surface_cb`; `ghostty_app_set_focus` on activate/resign; `ghostty_app_keyboard_changed` on layout change | `Ghostty/Ghostty.App.swift` (`init`, `wakeup`, `action`, `appTick`) |
| Surface | `ghostty_surface_config_new`, set platform/userdata/scale and the `io_*` fields, `ghostty_surface_new`; `ghostty_surface_free` on teardown | `Surface View/SurfaceView_AppKit.swift` `init`, `Ghostty/Ghostty.Surface.swift` |
| Metal layer | None: `ghostty_surface_new` makes the view layer-hosting with its own IOSurface layer. The view only keeps `layer.contentsScale` equal to the window's backing scale | `viewDidChangeBackingProperties`; Zig `src/renderer/Metal.zig` |
| Size and scale | `ghostty_surface_set_size(pixel w, h)` from `convertToBacking`, `ghostty_surface_set_content_scale`, then `ghostty_surface_size` for cells and pixels | `sizeDidChange`, `setSurfaceSize`, `viewDidChangeBackingProperties` |
| Screen | `ghostty_surface_set_display_id` on `NSWindow.didChangeScreenNotification` | `windowDidChangeScreen` |
| Focus | `ghostty_surface_set_focus` from `becomeFirstResponder` / `resignFirstResponder` | `focusDidChange` |
| Occlusion | `ghostty_surface_set_occlusion(visible)` when the window or pane is hidden | `Features/Terminal/BaseTerminalController.swift` |
| Keys | `ghostty_surface_key_translation_mods`, `interpretKeyEvents`, then `ghostty_surface_key` with text and `composing`; `ghostty_surface_key_is_binding` in `performKeyEquivalent` | `keyDown`, `keyUp`, `flagsChanged`, `performKeyEquivalent`, `keyAction` |
| IME | `NSTextInputClient`: `setMarkedText` → `ghostty_surface_preedit`; `insertText` → accumulated text; `firstRect` from `ghostty_surface_ime_point` | `extension Ghostty.SurfaceView: NSTextInputClient` |
| Mouse | `ghostty_surface_mouse_pos` (points, y flipped, `-1,-1` on exit), `mouse_button`, `mouse_scroll`, `mouse_pressure`; tracking area | `mouseMoved`, `mouseDown`, `scrollWheel`, `updateTrackingAreas` |
| Links | `ghostty_surface_link_at` and `ghostty_surface_free_link` (patch 0005): the link at a point (points as for `mouse_pos`) whatever modifiers are held, an OSC 8 URI or the matched text with its first and last viewport cells; `ghostty_surface_mods_changed` (patch 0005): a modifier change the view sends Ghostty no key for (rendered views), so the link under the mouse is highlighted or cleared without a move | `Ghostty.App.swift` (`openURL`, `setMouseShape`, `setMouseOverLink`) |
| Copy / paste / select all | `ghostty_surface_binding_action("copy_to_clipboard")` etc. | `copy(_:)`, `paste(_:)`, `selectAll(_:)` |
| Text for accessibility / find | `ghostty_surface_read_text`, `read_selection`, `free_text` | `cachedScreenContents`, accessibility extension |

## Per mode

| | stream (herdr-core) | rendered (Herdr) |
| --- | --- | --- |
| Grid | Report `ghostty_surface_size` columns/rows as the wanted size; `set_grid` to the member size the server reports | `set_grid` to the frame's cols/rows |
| `full` | `reset_terminal`, then `feed` | `reset_terminal`, then `feed` (every frame) |
| `append` | `feed` in order | none |
| Keys | `ghostty_surface_key` (Ghostty encodes) | `key_is_binding` true → `ghostty_surface_key`; otherwise build a semantic key/text event from the same `NSEvent` and IME text |
| Paste | `ghostty_surface_paste_text` | semantic paste |
| Copy | Ghostty's `copy_to_clipboard` | `read_selection`'s offsets (`row × cols + col`, the end the last selected cell) give the cells; with the view's `read_selection`, the frame's `top_row` and the selection whole on screen as one linear run, the text comes from `terminal.view.read_selection` (wrapped lines joined); otherwise, and on any refusal, Ghostty's selection text |
| Mouse | `ghostty_surface_mouse_*` (selection, or reports when the app asked) | `ghostty_surface_mouse_*` for selection; semantic mouse events to the server |
| `io_write_cb` INPUT | send as `bytes` | drop |
| `io_write_cb` REPLY | send as `automatic` | drop |

Ghostty only labels the bytes. What happens to `automatic` from several
viewers of one terminal is the protocol's rule, applied in the client
library and the backend.

## Letterbox

The pane is usually not a whole number of cells, and in both modes the
grid comes from the server. The SwiftUI pane sizes the NSView to
`cols * cell_width_px + padding` by `rows * cell_height_px + padding`
(pixels from `ghostty_surface_size`, divided by the backing scale) and
centres it; if the pane is smaller, the view takes the pane size and
Ghostty clips the right and bottom cells. Keep `window-padding-x/y` small
and `window-padding-balance = false` so the view size maps to cells exactly.

## Yahui's Ghostty config

Loaded from a file the app writes, never the user's Ghostty config.

| Key | Value | Why |
| --- | --- | --- |
| `background-opacity` | `0` | The pane's SwiftUI material shows through the default background |
| `background-blur` | `false` | Blur comes from the material |
| `window-padding-color` | `background` | Letterbox area is plain background |
| `confirm-close-surface` | `false` | The app owns closing |
| `title-report` | `false` | Keeps every query reply tagged REPLY |
| `keybind` | `clear`, then only copy, paste, select all, font size | All other shortcuts belong to the app shell |
| `link-url`, `link-osc8` | `true` | Plain URLs and paths and OSC 8 hyperlinks are links; the user may turn either off |
| `link-previews` | `true` | The link under the mouse is always reported, so its target shows before it opens |
| `font-family`, `font-size`, theme colours | from Yahui settings | |

Settings › Terminal › Ghostty config adds the user's own entries last, in
Ghostty's config syntax, so they win (`GhosttyUserConfig`). Entries that do
nothing around one host-fed pane are not written: windows, tabs, splits,
the quick terminal, platform chrome (`window-*` but `window-vsync`,
`macos-*` but `macos-option-as-alt`, `gtk-*`, …), the shell Ghostty would
start (`command`, `env`, `shell-integration`, …), and key bindings to
window, tab, split or app actions or with `global:`. Entries Yahui decides
are not written either: `clipboard-read`, `link-previews`, `config-file`. Ghostty checks
the rest: the text, with the skipped entries blanked, is loaded into a
config of its own, and each diagnostic `<path>:<line>:<key>: <message>`
names the line it rejects. The settings list both kinds under the box.
Entries for a setting with its own control (`font-family`, `font-size`,
`foreground`, `background`, `macos-option-as-alt`, `copy-on-select`,
`clipboard-write`) move that control when the text is applied, and a
control that changes rewrites its entries.

`ghostty_surface_update_config` applies later changes per surface.

## Actions the host handles

The `action_cb` switch in `Ghostty.App.swift` lists all actions. Yahui
handles the link actions in `GhosttyRuntime`, the same on macOS and iOS,
before the app's `onAction`:

| Action | What Yahui does |
| --- | --- |
| `OPEN_URL` | Returns true and opens nothing, so Ghostty's own opener never runs. Ghostty would resolve a path on this device's disk; the host opens links by its own rules from `link(at:)` (`ghostty_surface_link_at`) |
| `MOUSE_OVER_LINK` | The surface's `onLinkHover` gets the URI or matched text, nil when the mouse leaves the link; called on the main queue after Ghostty's call has returned |
| `MOUSE_SHAPE` | The surface's `linkPointer` is true while the shape is `POINTER` (the mouse is on a link with ⌘ held) |

Every other action goes to `onAction`; the Mac app's returns false and
the iPhone/iPad app sets none.

## Build options and linking

`apple/scripts/build-ghosttykit.sh` builds GhosttyKit with `-Di18n=false`
and `-Dsentry=false` (no in-process crash handler writing crash files into
Ghostty's state and cache directories). Ghostty's build still puts GNU
gettext `libintl` (LGPL-2.1-or-later) into the static library on Apple
platforms; nothing in Yahui references it, so the linker leaves it out of
the app. Never link GhosttyKit with `-all_load` or `-force_load`: that would
pull `libintl` into the app.

## Not used

Owned by Yahui's own shell, so the matching upstream code is not a
reference: windows and `TerminalController`, tabs, splits
(`ghostty_surface_split*`), the quick terminal, the command palette,
fullscreen, title prompts, undo/redo of closed surfaces, restorable state,
the inspector, update checks, `ghostty_surface_needs_confirm_quit`,
`ghostty_surface_process_exited`, `foreground_pid`, `tty_name`, child-exited
banners, secure-input auto-detection.

## iOS (iPhone, iPad)

The same surface and session code (`TerminalKit`, `TerminalSession`), with a
UIKit view instead of the AppKit one. Shared, in `TerminalKit`:
`GhosttySurfaceCore` (surface handle, IO queue, write bridge, feed / reset /
grid pin, reads, keys that are not platform events), the host API
(`TerminalSurfaceHosting`: the calls the Mac's view always had),
`GhosttyRuntime`, `HostedSurface` and `SurfaceRegistry`, `TerminalTheme`,
`TerminalKeys` (key names and Mac key codes, the key bar's sticky
modifiers). Per platform: the view (`TerminalSurfaceView.swift` AppKit,
`TerminalSurfaceView_UIKit.swift` UIKit), the iOS key bar and pane host.

| Step | iOS |
| --- | --- |
| Surface | `platform_tag = GHOSTTY_PLATFORM_IOS`, `platform.ios.uiview` |
| Metal layer | Ghostty adds its IOSurface layer as a **sublayer** (a UIView's layer cannot be replaced): the view sets that sublayer's frame to its bounds and its `contentsScale` to the screen scale in `layoutSubviews`, then `set_content_scale` and `set_size` (pixels) |
| Display | No display link and no `set_display_id`: the renderer draws when the terminal changes |
| Focus | `becomeFirstResponder` / `resignFirstResponder` → `ghostty_surface_set_focus` (and the software keyboard) |
| Keys | Ghostty's key codes are the **Mac virtual key codes** on iOS too (`input/keycodes.zig`): hardware keys arrive as HID usages (`UIKey.keyCode`), the key bar and the software keyboard as names and characters; `TerminalKeys` maps all of them to the Mac code, so `ghostty_surface_key` (stream) and the semantic events (rendered) are the Mac's |
| Software keyboard | `UIKeyInput.insertText` (one character: a key, with the bar's modifiers; more: committed text), `deleteBackward` (Backspace) |
| Hardware keyboard | `pressesBegan`: named keys and ⌃/⌥ chords are sent there; ⌘V pastes, ⌘C copies a selection, other ⌘ chords stay the app's; plain text goes on to `insertText` so input methods see it |
| IME | `UITextInput` whose document is the marked text only: `setMarkedText` → `ghostty_surface_preedit`; the commit arrives as `insertText`; candidates are placed at `ghostty_surface_ime_point` |
| Paste | Edit menu (long press) or ⌘V: `ghostty_surface_paste_text` (stream) or a semantic paste (rendered) |
| Scrollback | One-finger pan: stream views `ghostty_surface_mouse_scroll` (precision, as a trackpad); rendered views a semantic wheel (one line per 16 pt) to the backend, as the Mac does |
| Size | The pane host reports the pane area; the app reports the tab size with `PaneGeometry.phoneViewSize` (the shown pane fills the screen) and pins what the server answers; letterboxed top-left like the Mac |
