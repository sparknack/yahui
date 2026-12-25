#if os(macOS)
import AppKit
import QuartzCore

/// Full screen: the opaque block of the revealed titlebar behind the traffic lights, made clear.
///
/// In full screen AppKit moves the titlebar into a window of its own that slides down below the
/// menu bar, over the content's top row (`FullScreenReveal`). Because the titlebar is transparent
/// over a window with a background colour (both are the design), AppKit shows an opaque layer
/// there behind the traffic lights (its "opaque backstop"), as wide as the sidebar, painted once
/// with the window background colour. Everything else of that window is clear or hidden: its
/// background views and their separator are hidden, the material beside the backstop is hidden.
/// So with the backstop clear the traffic lights sit on the app's own top row, which keeps their
/// place free (`TopRow`). No public property reaches the layer: an appearance on the window or on
/// the titlebar's window does not repaint it, a titlebar accessory is laid out beside the traffic
/// lights rather than behind them, and the toolbar's style is not what shows it. So the layer is
/// looked up by AppKit's name for it and given no colour: on entering full screen, when the
/// titlebar is revealed and on every appearance change (`WindowConfigurationView`).
///
/// What this depends on (macOS 26): in full screen the close button's window is the titlebar's own
/// window; that window's layer tree holds a `CALayer` named `NSOpaqueBackstop`; AppKit does not
/// paint it again on its own. When AppKit changes any of that, nothing is found and nothing is
/// done (no crash, no other layer touched), and the block shows behind the traffic lights again.
@MainActor enum FullScreenTitlebarBackstop {
    /// AppKit's name for the layer.
    static let layerName = "NSOpaqueBackstop"
    /// How deep under the titlebar window's root the layer is looked for (AppKit's is two down:
    /// the frame view's layer, then the content view's).
    static let searchDepth = 4

    /// Clears the backstop of `window`'s full-screen titlebar. Whether a backstop was found; nothing
    /// is done when `window` is not in full screen or its titlebar is still its own.
    @discardableResult
    static func clear(_ window: NSWindow) -> Bool {
        guard window.styleMask.contains(.fullScreen),
              let titlebar = window.standardWindowButton(.closeButton)?.window, titlebar !== window,
              let root = titlebar.contentView?.superview?.layer ?? titlebar.contentView?.layer else { return false }
        return clear(in: root)
    }

    /// The layer named `layerName` under `root` (at most `searchDepth` levels down) loses its colour.
    /// Whether one was found.
    @discardableResult
    static func clear(in root: CALayer) -> Bool {
        guard let layer = find(layerName, in: root, depth: searchDepth) else { return false }
        guard layer.backgroundColor != nil else { return true }
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        layer.backgroundColor = nil
        CATransaction.commit()
        return true
    }

    private static func find(_ name: String, in layer: CALayer, depth: Int) -> CALayer? {
        if layer.name == name { return layer }
        guard depth > 0 else { return nil }
        for sublayer in layer.sublayers ?? [] {
            if let found = find(name, in: sublayer, depth: depth - 1) { return found }
        }
        return nil
    }
}
#endif
