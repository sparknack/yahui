#if os(macOS)
import AppKit
import GhosttyKit
import Testing
@testable import TerminalKit

/// A runtime and a Mac surface view whose first row holds three links: an
/// OSC 8 hyperlink drawn as "docs", a URL followed by a full stop, and a
/// relative path with a line.
@MainActor
struct LinkSurface {
    static let row = "\u{1b}]8;;https://example.com/a\u{1b}\\docs\u{1b}]8;;\u{1b}\\ see https://example.com/b. and ./x/y.rs:3"
    /// The terminal's grid, pinned before the first output. The view's size
    /// reaches the terminal only after Ghostty's resize delay (until then it
    /// keeps the surface's first, smaller size), so the grid the view reports
    /// is not yet the one the output is written in.
    static let cols = 80
    static let rows = 20
    let runtime: GhosttyRuntime
    let view: TerminalSurfaceView

    init(config: String = GhosttyRuntime.defaultConfig) async throws {
        runtime = try GhosttyRuntime(configText: config)
        view = TerminalSurfaceView(runtime: runtime, frame: NSRect(x: 0, y: 0, width: 1600, height: 400), label: "links")
        view.setFrameSize(NSSize(width: 1600, height: 400))
        view.setGrid(cols: Self.cols, rows: Self.rows)
        await feed(Self.row)
    }

    /// Feeds output and waits until Ghostty parsed it (the completion runs on the view's IO queue).
    func feed(_ text: String) async {
        await withCheckedContinuation { c in view.feed(Data(text.utf8)) { @Sendable in c.resume() } }
    }

    /// The middle of a cell in the view's points from its top left, as
    /// `ghostty_surface_mouse_pos` takes them (Ghostty multiplies them by
    /// the content scale the view gave the surface: the main screen's).
    func point(_ col: Int, _ row: Int) -> CGPoint {
        let z = view.viewSize()!
        let scale = NSScreen.main?.backingScaleFactor ?? 2
        return CGPoint(x: (CGFloat(col) + 0.5) * CGFloat(z.cellWidthPx) / scale,
                       y: (CGFloat(row) + 0.5) * CGFloat(z.cellHeightPx) / scale)
    }

    func move(to p: CGPoint, _ mods: ghostty_input_mods_e) {
        ghostty_surface_mouse_pos(view.surface!, p.x, p.y, mods)
    }

    /// Runs what is queued on the main queue so far.
    static func drainMain() async {
        await withCheckedContinuation { c in DispatchQueue.main.async { c.resume() } }
    }
}

/// Ghostty's link actions end in the runtime on both platforms: Yahui opens
/// links by its own rules, never through Ghostty.
@MainActor @Suite("Link actions")
struct LinkActionTests {
    /// A ⌘-click on a link makes Ghostty send OPEN_URL, which the runtime
    /// takes and drops (Ghostty's own opener never runs); the hover's
    /// MOUSE_SHAPE and MOUSE_OVER_LINK go to the view. The host's `onAction`
    /// sees none of them.
    @Test func linkActionsNeverReachTheHost() async throws {
        let s = try await LinkSurface()
        defer { s.view.close() }
        var seen: [UInt32] = []
        s.runtime.onAction = { _, action in seen.append(action.tag.rawValue); return false }
        s.move(to: s.point(1, 0), GHOSTTY_MODS_SUPER)
        let surface = try #require(s.view.surface)
        _ = ghostty_surface_mouse_button(surface, GHOSTTY_MOUSE_PRESS, GHOSTTY_MOUSE_LEFT, GHOSTTY_MODS_SUPER)
        let taken = ghostty_surface_mouse_button(surface, GHOSTTY_MOUSE_RELEASE, GHOSTTY_MOUSE_LEFT, GHOSTTY_MODS_SUPER)
        #expect(taken, "Ghostty took the click as the link's")
        let link: Set<UInt32> = [GHOSTTY_ACTION_OPEN_URL.rawValue, GHOSTTY_ACTION_MOUSE_OVER_LINK.rawValue,
                                 GHOSTTY_ACTION_MOUSE_SHAPE.rawValue]
        #expect(seen.filter(link.contains).isEmpty, "actions the host saw: \(seen)")
    }
}
#endif
