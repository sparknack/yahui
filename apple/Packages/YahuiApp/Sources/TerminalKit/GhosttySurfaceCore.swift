import AppState
import Foundation
import GhosttyKit
import TerminalSession

/// The platform-neutral half of a host-fed Ghostty surface: the surface
/// handle, its IO queue and write bridge, the host data calls (feed, the
/// reset before a repaint, grid pin), reading back, and keys that are not platform events (the
/// iPhone/iPad key bar, software keyboard text). Owned by the Mac's AppKit
/// `TerminalSurfaceView` and the UIKit one, which add the view, its events
/// and IME (apple/ghostty/EMBEDDING.md).
///
/// Threads: `feed`, `prepareRepaint` and `setGrid` run on `ioQueue`, never on
/// the main thread (parsing can block until the main thread's app tick
/// drains the surface's mailbox); everything else on the main thread.
public final class GhosttySurfaceCore {
    public private(set) var surface: ghostty_surface_t?
    public let ioQueue: DispatchQueue
    let bridge = TerminalIOBridge()
    /// Repaints started, each with a full reset (diagnostics: a reset blanks the screen until
    /// the paint is fed).
    public private(set) var repaintCount = 0

    init(label: String) {
        ioQueue = DispatchQueue(label: "yahui.terminal.io.\(label)")
    }

    /// Makes the manual-IO surface for a view (an NSView on macOS, a UIView on iOS).
    func create(runtime: GhosttyRuntime, view: UnsafeMutableRawPointer, scale: Double) {
        var cfg = ghostty_surface_config_new()
        cfg.userdata = view
        #if os(macOS)
        cfg.platform_tag = GHOSTTY_PLATFORM_MACOS
        cfg.platform = ghostty_platform_u(macos: ghostty_platform_macos_s(nsview: view))
        #else
        cfg.platform_tag = GHOSTTY_PLATFORM_IOS
        cfg.platform = ghostty_platform_u(ios: ghostty_platform_ios_s(uiview: view))
        #endif
        cfg.scale_factor = scale
        cfg.io_mode = GHOSTTY_SURFACE_IO_MANUAL
        cfg.io_write_cb = TerminalIOBridge.callback
        cfg.io_userdata = Unmanaged.passUnretained(bridge).toOpaque()
        surface = ghostty_surface_new(runtime.app, &cfg)
    }

    /// Stops the surface. Call after the last `feed` (the queue is drained first).
    func close() {
        guard let s = surface else { return }
        surface = nil
        ioQueue.sync {}
        ghostty_surface_free(s)
    }

    func applyConfig(_ config: ghostty_config_t) {
        if let s = surface { ghostty_surface_update_config(s, config) }
    }

    // MARK: - Host data (ioQueue)

    func feed(_ data: Data, completion: (() -> Void)?) {
        ioQueue.async { [weak self] in
            if let s = self?.surface, !data.isEmpty {
                data.withUnsafeBytes { buf in
                    ghostty_surface_feed(s, buf.bindMemory(to: UInt8.self).baseAddress, UInt(buf.count))
                }
            }
            completion?()
        }
    }

    /// Before the backend's paint (`TerminalSurface.prepareRepaint`): a full reset, the parser
    /// included, so the emulator starts as a new one does: main screen, default modes, nothing
    /// above the screen. The paint brings the history itself.
    func prepareRepaint() {
        repaintCount += 1
        ioQueue.async { [weak self] in
            if let s = self?.surface { ghostty_surface_reset_terminal(s) }
        }
    }

    func setGrid(cols: Int, rows: Int) {
        ioQueue.async { [weak self] in
            if let s = self?.surface { _ = ghostty_surface_set_grid(s, UInt16(cols), UInt16(rows)) }
        }
    }

    // MARK: - Reading back (main thread)

    func viewSize() -> TerminalGridSize? {
        guard let s = surface else { return nil }
        let z = ghostty_surface_size(s)
        return TerminalGridSize(cols: Int(z.columns), rows: Int(z.rows), widthPx: Int(z.width_px), heightPx: Int(z.height_px),
                                cellWidthPx: Int(z.cell_width_px), cellHeightPx: Int(z.cell_height_px))
    }

    func screenText() -> String {
        guard let s = surface else { return "" }
        var text = ghostty_text_s()
        let sel = ghostty_selection_s(
            top_left: ghostty_point_s(tag: GHOSTTY_POINT_VIEWPORT, coord: GHOSTTY_POINT_COORD_TOP_LEFT, x: 0, y: 0),
            bottom_right: ghostty_point_s(tag: GHOSTTY_POINT_VIEWPORT, coord: GHOSTTY_POINT_COORD_BOTTOM_RIGHT, x: 0, y: 0),
            rectangle: false)
        guard ghostty_surface_read_text(s, sel, &text) else { return "" }
        defer { ghostty_surface_free_text(s, &text) }
        guard let p = text.text else { return "" }
        return String(decoding: UnsafeRawBufferPointer(start: p, count: Int(text.text_len)), as: UTF8.self)
    }

    func selectionText() -> String? {
        guard let s = surface, ghostty_surface_has_selection(s) else { return nil }
        var text = ghostty_text_s()
        guard ghostty_surface_read_selection(s, &text) else { return nil }
        defer { ghostty_surface_free_text(s, &text) }
        guard let p = text.text else { return nil }
        return String(decoding: UnsafeRawBufferPointer(start: p, count: Int(text.text_len)), as: UTF8.self)
    }

    /// The selection's text and where Ghostty says it lies on the viewport
    /// (nil without a selection).
    func selectionSnapshot() -> TerminalSelectionSnapshot? {
        guard let s = surface, ghostty_surface_has_selection(s) else { return nil }
        var text = ghostty_text_s()
        guard ghostty_surface_read_selection(s, &text) else { return nil }
        defer { ghostty_surface_free_text(s, &text) }
        let t = text.text.map { String(decoding: UnsafeRawBufferPointer(start: $0, count: Int(text.text_len)), as: UTF8.self) } ?? ""
        // No part of it in the viewport: Ghostty reports -1 and zero offsets.
        let inViewport = text.tl_px_x >= 0 && text.tl_px_y >= 0
        return TerminalSelectionSnapshot(text: t, inViewport: inViewport,
                                         offsetStart: Int(text.offset_start), offsetLen: Int(text.offset_len))
    }

    /// The drawn text of the linear run of viewport cells from `start` to
    /// `end` (both included), read as a selection would be.
    func viewportText(from start: ViewportCell, to end: ViewportCell) -> String? {
        guard let s = surface else { return nil }
        var text = ghostty_text_s()
        let sel = ghostty_selection_s(
            top_left: ghostty_point_s(tag: GHOSTTY_POINT_VIEWPORT, coord: GHOSTTY_POINT_COORD_EXACT,
                                      x: UInt32(start.col), y: UInt32(start.row)),
            bottom_right: ghostty_point_s(tag: GHOSTTY_POINT_VIEWPORT, coord: GHOSTTY_POINT_COORD_EXACT,
                                          x: UInt32(end.col), y: UInt32(end.row)),
            rectangle: false)
        guard ghostty_surface_read_text(s, sel, &text) else { return nil }
        defer { ghostty_surface_free_text(s, &text) }
        guard let p = text.text else { return "" }
        return String(decoding: UnsafeRawBufferPointer(start: p, count: Int(text.text_len)), as: UTF8.self)
    }

    // MARK: - The user's copies (main thread)

    /// A copy the user made of the local selection put `text` on the pasteboard: Copy on select, ⌘C, Edit › Copy, the
    /// touch edit menu's Copy. Never a program's clipboard write (OSC 52). The host sets it: `HostedSurface`.
    public var onUserCopy: ((String) -> Void)?
    /// Ghostty is handling the user's own input on this surface (a key, a mouse button, a binding the user invoked).
    private var userInputDepth = 0

    /// `body` hands the user's input to Ghostty: a clipboard write Ghostty makes during it is the user's copy. Ghostty
    /// copies a selection inside the call that takes the input (a mouse release, a copy binding); a program's write
    /// reaches the surface later, in the app tick.
    func userInput<T>(_ body: () -> T) -> T {
        userInputDepth += 1
        defer { userInputDepth -= 1 }
        return body()
    }

    /// Whether a clipboard write Ghostty makes now is the user's copy (`userInput`).
    var writesForTheUser: Bool { Thread.isMainThread && userInputDepth > 0 }

    /// The user copied `text` of the local selection to the pasteboard.
    public func noteUserCopy(_ text: String) { onUserCopy?(text) }

    // MARK: - Links (main thread)

    /// Ghostty's link under the mouse while ⌘ is held (MOUSE_OVER_LINK): the
    /// URI of an OSC 8 hyperlink or the matched text; nil when the mouse
    /// left it or ⌘ went up. Called on the main queue after the Ghostty call
    /// that found it has returned, so it may call back into the surface.
    public var onLinkHover: ((String?) -> Void)?
    /// Ghostty asks for the pointing hand (MOUSE_SHAPE `POINTER`: the mouse
    /// is on a link with ⌘ held). Set during the call that changed it
    /// (`ghostty_surface_mouse_pos`, `modsChanged`, a key).
    public internal(set) var linkPointer = false
    /// Where the view sends a link the user opens, copies or asks the menu of, with the link its menu
    /// was built for (its resolution and the text it showed; nil from a gesture: the host knows what its
    /// pill shows). Its gestures and menus call it on the main thread; the host sets it: `HostedSurface`.
    public var onLink: ((TerminalLinkHit, TerminalMenuLink?, LinkIntent) -> Void)?
    /// What a link stands for before it is opened (the hovered link's pill, the touch link menu, the
    /// Mac's right-click menu): its session's resolution; nil while the view has no session. The host
    /// sets it: `HostedSurface`.
    public var linkResolver: TerminalLinkResolver?

    /// The link at `point` (points from the view's top left, as for
    /// `ghostty_surface_mouse_pos`) whatever modifiers are held, or nil; nil
    /// too for a text too long to be a link (`LinkRules.offered`). Opens nothing.
    public func link(at point: CGPoint) -> TerminalLinkHit? {
        guard let s = surface else { return nil }
        var l = ghostty_surface_link_s()
        guard ghostty_surface_link_at(s, Double(point.x), Double(point.y), &l) else { return nil }
        defer { ghostty_surface_free_link(s, &l) }
        let text = l.text.map { String(decoding: UnsafeRawBufferPointer(start: $0, count: Int(l.text_len)), as: UTF8.self) } ?? ""
        guard LinkRules.offered(text) else { return nil }
        return TerminalLinkHit(text: text, osc8: l.osc8,
                               start: ViewportCell(col: Int(l.start_col), row: Int(l.start_row)),
                               end: ViewportCell(col: Int(l.end_col), row: Int(l.end_row)))
    }

    /// The modifiers held changed with no key event for Ghostty (rendered
    /// views send it no modifier keys): it highlights or clears the link
    /// under the mouse at the last `ghostty_surface_mouse_pos` point.
    public func modsChanged(_ mods: ghostty_input_mods_e) {
        guard let s = surface else { return }
        ghostty_surface_mods_changed(s, mods)
    }

    // MARK: - Keys that are not platform events

    /// One key from the key bar or the software keyboard, through Ghostty's
    /// encoder (stream views). `key`: the shared key description.
    func encodeKey(_ key: TerminalKeys.Key, mods: TerminalKeys.Mods, action: ghostty_input_action_e = GHOSTTY_ACTION_PRESS) {
        guard let s = surface else { return }
        var k = ghostty_input_key_s()
        k.action = action
        k.keycode = key.macKeyCode
        k.mods = ghostty_input_mods_e(mods.ghostty)
        // Shift is consumed by a character the keyboard already shifted.
        k.consumed_mods = ghostty_input_mods_e(key.character != nil ? mods.intersection(.shift).ghostty : 0)
        k.composing = false
        k.unshifted_codepoint = key.unshiftedCodepoint
        if let text = key.character, action != GHOSTTY_ACTION_RELEASE {
            text.withCString { p in
                k.text = p
                _ = userInput { ghostty_surface_key(s, k) }
            }
        } else {
            k.text = nil
            _ = userInput { ghostty_surface_key(s, k) }
        }
    }

    /// Committed text with no key behind it (IME commits, dictation, paste-like input).
    func encodeText(_ text: String) {
        guard let s = surface else { return }
        text.withCString { p in
            var k = ghostty_input_key_s()
            k.action = GHOSTTY_ACTION_PRESS
            k.keycode = 0
            k.mods = GHOSTTY_MODS_NONE
            k.consumed_mods = GHOSTTY_MODS_NONE
            k.text = p
            k.composing = false
            _ = ghostty_surface_key(s, k)
        }
    }

    func preedit(_ text: String?) {
        guard let s = surface else { return }
        if let text, !text.isEmpty {
            text.withCString { p in ghostty_surface_preedit(s, p, UInt(text.utf8.count)) }
        } else {
            ghostty_surface_preedit(s, nil, 0)
        }
    }

    func paste(_ text: String) {
        guard let s = surface else { return }
        // As a paste: bracketed when the program asked for it.
        text.withCString { p in ghostty_surface_paste_text(s, p, UInt(text.utf8.count)) }
    }
}

/// What both surface views offer the host beyond their platform events:
/// the data calls and reads of `GhosttySurfaceCore`, with the same names
/// the Mac's view always had.
public protocol TerminalSurfaceHosting: AnyObject {
    var core: GhosttySurfaceCore { get }
}

extension TerminalSurfaceHosting {
    public var surface: ghostty_surface_t? { core.surface }
    public var ioQueue: DispatchQueue { core.ioQueue }
    public var repaintCount: Int { core.repaintCount }

    /// Bytes the terminal writes (Ghostty's threads).
    public var onWrite: ((TerminalWriteSource, Data) -> Void)? {
        get { core.bridge.onWrite }
        set { core.bridge.onWrite = newValue }
    }

    /// Applies a new config (theme colours) to this surface.
    public func applyConfig(_ config: ghostty_config_t) { core.applyConfig(config) }

    /// Output bytes, as if from a pty. Runs on `ioQueue`.
    public func feed(_ data: Data, completion: (() -> Void)? = nil) { core.feed(data, completion: completion) }

    /// Before the backend's paint, at the grid pinned for it: a full reset, the lines above the
    /// screen included. Runs on `ioQueue`, ordered with `feed`.
    public func prepareRepaint() { core.prepareRepaint() }

    /// Pin the terminal grid (0 x 0 follows the view). Runs on `ioQueue`, ordered with `feed`.
    public func setGrid(cols: Int, rows: Int) { core.setGrid(cols: cols, rows: rows) }

    public func unpinGrid() { setGrid(cols: 0, rows: 0) }

    /// Waits until everything queued on `ioQueue` ran.
    public func flushIO() { core.ioQueue.sync {} }

    /// The grid the view's size holds (not a pinned grid).
    public func viewSize() -> TerminalGridSize? { core.viewSize() }

    /// The visible screen as text (rows joined by newlines).
    public func screenText() -> String { core.screenText() }

    /// The local selection's text (nil without one).
    public func selectionText() -> String? { core.selectionText() }

    /// Ghostty's link under the mouse while ⌘ is held (`GhosttySurfaceCore.onLinkHover`).
    public var onLinkHover: ((String?) -> Void)? {
        get { core.onLinkHover }
        set { core.onLinkHover = newValue }
    }

    /// Ghostty asks for the pointing hand over a link (`GhosttySurfaceCore.linkPointer`).
    public var linkPointer: Bool { core.linkPointer }

    /// A link the user opens, copies or asks the menu of, with the link its menu was built for
    /// (`GhosttySurfaceCore.onLink`): the view calls it, the host sets it.
    public var onLink: ((TerminalLinkHit, TerminalMenuLink?, LinkIntent) -> Void)? {
        get { core.onLink }
        set { core.onLink = newValue }
    }

    /// What a link stands for before it is opened (`GhosttySurfaceCore.linkResolver`): the host sets it.
    public var linkResolver: TerminalLinkResolver? {
        get { core.linkResolver }
        set { core.linkResolver = newValue }
    }

    /// The link at a point of the view (points from its top left), whatever modifiers are held.
    public func link(at point: CGPoint) -> TerminalLinkHit? { core.link(at: point) }

    /// Modifiers changed with no key event for Ghostty: it refreshes the link under the mouse.
    public func modsChanged(_ mods: ghostty_input_mods_e) { core.modsChanged(mods) }

    public func setOccluded(_ occluded: Bool) {
        if let s = surface { ghostty_surface_set_occlusion(s, !occluded) }
    }
}
