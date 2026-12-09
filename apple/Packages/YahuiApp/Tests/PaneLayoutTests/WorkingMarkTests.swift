#if os(macOS)
import AppKit
import Testing
@testable import ChatHost

/// The working mark turned by Core Animation: SwiftUI's symbol as vector dots,
/// one turn started per start (never per update or frame), none under Reduce Motion.
@Suite("Working mark") @MainActor
struct WorkingMarkTests {
    @Test func theGlyphIsTheSymbolsDots() throws {
        let g = try #require(WorkingMark.glyph(dark: false))
        #expect(g.dots == 20, "circle.dotted draws 20 dots")
        #expect(g.size.width > 8 && g.size.width < 16 && g.size.height > 8 && g.size.height < 16, "\(g.size)")
        #expect(g.centre.x > 0 && g.centre.x < g.size.width && g.centre.y > 0 && g.centre.y < g.size.height)
        #expect(WorkingMark.glyph(dark: false)?.path === g.path, "drawn once")
    }

    @Test func aTurnStartsOncePerStart() {
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 40, height: 40), styleMask: [.borderless],
                              backing: .buffered, defer: true)
        let view = WorkingMarkView()
        let before = WorkingMarkView.started
        view.update(glyph: WorkingMark.glyph(dark: false), animating: true)
        #expect(WorkingMarkView.started == before, "no turn outside a window")
        window.contentView?.addSubview(view)
        for _ in 0..<10 { view.update(glyph: WorkingMark.glyph(dark: false), animating: true) }
        #expect(WorkingMarkView.started == before + 1)
        let turn = view.mark.animation(forKey: WorkingMarkView.key) as? CABasicAnimation
        #expect(turn?.duration == 2 && turn?.repeatCount == .infinity && (turn?.toValue as? Double ?? 0) < 0, "clockwise, 2 s a turn")
        // Reduce Motion: the symbol stands still.
        view.update(glyph: WorkingMark.glyph(dark: false), animating: false)
        #expect(view.mark.animation(forKey: WorkingMarkView.key) == nil)
        #expect(WorkingMarkView.started == before + 1)
    }
}
#endif
