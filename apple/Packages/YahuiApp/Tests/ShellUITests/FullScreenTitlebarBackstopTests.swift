#if os(macOS)
import AppKit
import QuartzCore
import Testing
@testable import ShellUI

/// Full screen: the titlebar's opaque block behind the traffic lights is AppKit's layer named
/// `NSOpaqueBackstop`, painted once by AppKit; it takes the window background colour of the
/// window's appearance whenever the app repaints it. The layers here are made by the test, in
/// the shape AppKit gives them; the real layer exists only in full screen, which the walkthrough
/// checks on the screen.
@Suite("Full-screen titlebar backstop") @MainActor
struct FullScreenTitlebarBackstopTests {
    private let light = NSAppearance(named: .aqua)!
    private let dark = NSAppearance(named: .darkAqua)!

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

    @Test func theBackstopTakesTheWindowBackgroundOfTheNewTheme() {
        #expect(windowBackground(light) != windowBackground(dark), "the two themes differ")
        // Made in a light launch, then the theme turns dark, and light again.
        let layers = titlebarLayers(backstop: windowBackground(light))
        #expect(FullScreenTitlebarBackstop.repaint(in: layers.root, appearance: dark))
        #expect(layers.backstop.backgroundColor == windowBackground(dark))
        #expect(FullScreenTitlebarBackstop.repaint(in: layers.root, appearance: light))
        #expect(layers.backstop.backgroundColor == windowBackground(light))
        #expect(layers.shadow.backgroundColor == CGColor(gray: 0.5, alpha: 1), "no other layer is touched")
    }

    @Test func withoutTheNamedLayerNothingIsTouched() {
        // AppKit renamed the layer: nothing is found and nothing changes.
        let renamed = titlebarLayers(backstop: windowBackground(light))
        renamed.backstop.name = "SomethingElse"
        #expect(!FullScreenTitlebarBackstop.repaint(in: renamed.root, appearance: dark))
        #expect(renamed.backstop.backgroundColor == windowBackground(light))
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
        deep.backgroundColor = windowBackground(light)
        parent.addSublayer(deep)
        #expect(!FullScreenTitlebarBackstop.repaint(in: root, appearance: dark))
        #expect(deep.backgroundColor == windowBackground(light))

        // No layers at all.
        #expect(!FullScreenTitlebarBackstop.repaint(in: CALayer(), appearance: dark))
    }

    @Test func aWindowOutOfFullScreenIsLeftAlone() {
        // Windowed, the titlebar is the window's own: there is no titlebar window to look in.
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 320, height: 200),
                              styleMask: [.titled, .closable, .miniaturizable], backing: .buffered, defer: true)
        window.isReleasedWhenClosed = false
        #expect(!FullScreenTitlebarBackstop.repaint(window))
    }
}
#endif
