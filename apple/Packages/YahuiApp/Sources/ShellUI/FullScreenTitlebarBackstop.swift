#if os(macOS)
import AppKit
import QuartzCore

/// Full screen: the opaque block of the revealed titlebar behind the traffic lights.
///
/// In full screen AppKit moves the titlebar into a window of its own and, because the titlebar
/// is transparent over a window with a background colour (both are the design), shows an opaque
/// layer behind the traffic lights there (its "opaque backstop"). AppKit paints that layer once,
/// when it makes it, with the window background colour in the appearance it holds as current
/// outside drawing, and that stays the one the app launched with: after a theme change the block
/// kept the launch theme while everything around it followed. No public property reaches the
/// layer: an appearance on the window or on the titlebar's window does not repaint it, a
/// titlebar accessory is laid out beside the traffic lights rather than behind them, and the
/// toolbar's style is not what shows it. So the layer is looked up by AppKit's name for it and
/// painted again: on every appearance change, on entering full screen and when the titlebar is
/// revealed (`WindowConfigurationView`).
///
/// What this depends on (macOS 26 and 27): in full screen the close button's window is the
/// titlebar's own window; that window's layer tree holds a `CALayer` named `NSOpaqueBackstop`;
/// AppKit does not paint it again on its own. When AppKit changes any of that, nothing is found
/// and nothing is done (no crash, no other layer touched), and the block shows the launch theme
/// again after a theme change: the walkthrough's full-screen theme check reads the pixels
/// behind the traffic lights after a switch and fails then.
@MainActor enum FullScreenTitlebarBackstop {
    /// AppKit's name for the layer.
    static let layerName = "NSOpaqueBackstop"
    /// How deep under the titlebar window's root the layer is looked for (AppKit's is two down:
    /// the frame view's layer, then the content view's).
    static let searchDepth = 4

    /// Paints the backstop of `window`'s full-screen titlebar in `window`'s appearance (the
    /// titlebar's window takes its appearance from it). Whether a backstop was found; nothing is
    /// done when `window` is not in full screen or its titlebar is still its own.
    @discardableResult
    static func repaint(_ window: NSWindow) -> Bool {
        guard window.styleMask.contains(.fullScreen),
              let titlebar = window.standardWindowButton(.closeButton)?.window, titlebar !== window,
              let root = titlebar.contentView?.superview?.layer ?? titlebar.contentView?.layer else { return false }
        return repaint(in: root, appearance: window.effectiveAppearance)
    }

    /// The layer named `layerName` under `root` (at most `searchDepth` levels down) takes the
    /// window background colour of `appearance`, as AppKit paints it. Whether one was found.
    @discardableResult
    static func repaint(in root: CALayer, appearance: NSAppearance) -> Bool {
        guard let layer = find(layerName, in: root, depth: searchDepth) else { return false }
        var color: CGColor?
        appearance.performAsCurrentDrawingAppearance { color = NSColor.windowBackgroundColor.cgColor }
        guard let color, layer.backgroundColor != color else { return true }
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        layer.backgroundColor = color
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
