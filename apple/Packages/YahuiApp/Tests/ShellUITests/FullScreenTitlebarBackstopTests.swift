#if os(macOS)
import AppKit
import QuartzCore
import Testing
@testable import ShellUI

/// Full screen: the titlebar's opaque block behind the traffic lights is AppKit's layer named
/// `NSOpaqueBackstop`, painted once by AppKit with the window background colour; the app clears it,
/// so the traffic lights sit on the app's own top row. The layers here are made by the test, in the
/// shape AppKit gives them; the real layer exists only in full screen, which is checked on the screen.
@Suite("Full-screen titlebar backstop") @MainActor
struct FullScreenTitlebarBackstopTests {
    private func windowBackground(_ appearance: NSAppearance) -> CGColor {
        var color: CGColor?
        appearance.performAsCurrentDrawingAppearance { color = NSColor.windowBackgroundColor.cgColor }
        return color!
    }

    /// The titlebar window's layers as AppKit has them: the frame view's layer, the content view's
    /// under it, and in that the backstop beside AppKit's shadow layer.
    private func titlebarLayers(backstop color: CGColor) -> (root: CALayer, backstop: CALayer, shadow: CALayer) {
        let root = CALayer(), content = CALayer(), backstop = CALayer(), shadow = CALayer()
        backstop.name = FullScreenTitlebarBackstop.layerName
        backstop.backgroundColor = color
        shadow.name = "NSShadow"
        shadow.backgroundColor = CGColor(gray: 0.5, alpha: 1)
        content.addSublayer(backstop)
        content.addSublayer(shadow)
        root.addSublayer(content)
        return (root, backstop, shadow)
    }

    @Test func theBackstopIsMadeClearInEitherTheme() {
        for appearance in [NSAppearance(named: .aqua)!, NSAppearance(named: .darkAqua)!] {
            let layers = titlebarLayers(backstop: windowBackground(appearance))
            #expect(FullScreenTitlebarBackstop.clear(in: layers.root))
            #expect(layers.backstop.backgroundColor == nil, "\(appearance.name.rawValue)")
            // Again (the next reveal): still found, still clear.
            #expect(FullScreenTitlebarBackstop.clear(in: layers.root))
            #expect(layers.backstop.backgroundColor == nil)
            #expect(layers.shadow.backgroundColor == CGColor(gray: 0.5, alpha: 1), "no other layer is touched")
        }
    }

    @Test func withoutTheNamedLayerNothingIsTouched() {
        let light = windowBackground(NSAppearance(named: .aqua)!)
        // AppKit renamed the layer: nothing is found and nothing changes.
        let renamed = titlebarLayers(backstop: light)
        renamed.backstop.name = "SomethingElse"
        #expect(!FullScreenTitlebarBackstop.clear(in: renamed.root))
        #expect(renamed.backstop.backgroundColor == light)
        #expect(renamed.shadow.backgroundColor == CGColor(gray: 0.5, alpha: 1))

        // Moved deeper than the search goes.
        let root = CALayer()
        var parent = root
        for _ in 0..<FullScreenTitlebarBackstop.searchDepth {
            let next = CALayer()
            parent.addSublayer(next)
            parent = next
        }
        let deep = CALayer()
        deep.name = FullScreenTitlebarBackstop.layerName
        deep.backgroundColor = light
        parent.addSublayer(deep)
        #expect(!FullScreenTitlebarBackstop.clear(in: root))
        #expect(deep.backgroundColor == light)

        // No layers at all.
        #expect(!FullScreenTitlebarBackstop.clear(in: CALayer()))
    }

    @Test func aWindowOutOfFullScreenIsLeftAlone() {
        // Windowed, the titlebar is the window's own: there is no titlebar window to look in.
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 320, height: 200),
                              styleMask: [.titled, .closable, .miniaturizable], backing: .buffered, defer: true)
        window.isReleasedWhenClosed = false
        #expect(!FullScreenTitlebarBackstop.clear(window))
    }
}
#endif
