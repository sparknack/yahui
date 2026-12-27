import CoreGraphics
import Testing
@testable import AppState
@testable import TerminalSession

/// The peek's view of one unplaced terminal: its open and each resize reach the runtime only at rest; the open
/// carries the view's theme, and a change goes as its theme input.
@Suite("One terminal's view") @MainActor
struct OneTerminalViewTests {
    static let cell = CGSize(width: 8, height: 16)

    @Test func theOpenAndEachResizeGoOnlyAtRest() async {
        let c = FakeViewClient()
        let surf = Surfaces()
        let clock = RestClock()
        let rest = LayoutRest(schedule: clock.schedule)
        let s = TabTerminalSession(client: c, machineId: "m", terminalId: "x7", theme: .test, makeSurface: surf.factory)
        s.rest = rest
        // The overlay's appear animation holds the layout; its content is measured meanwhile.
        let appear = rest.hold()
        s.fit(area: CGSize(width: 40, height: 20), cell: Self.cell)
        s.fit(area: CGSize(width: 800, height: 480), cell: Self.cell)
        s.fit(area: CGSize(width: 880, height: 480), cell: Self.cell)
        clock.advance(.seconds(1))
        #expect(c.openedTerminal.isEmpty && s.phase == .idle, "nothing while the overlay comes in")
        appear.release()
        clock.advance()
        await until { s.phase == .open }
        #expect(c.openedTerminal.map { "\($0.terminal) \($0.cols)x\($0.rows)" } == ["x7 110x30"], "once, at the size it came to rest at")
        #expect(c.opened.isEmpty, "a view of the terminal, not of a tab")
        let v = c.views[0]
        #expect(v.inputs.isEmpty)
        #expect(c.openedThemes == [.test], "the open carries the view's theme")

        // The window resized: nothing until the layout is at rest, then the last size once.
        let drag = rest.hold()
        s.fit(area: CGSize(width: 640, height: 480), cell: Self.cell)
        s.fit(area: CGSize(width: 720, height: 320), cell: Self.cell)
        clock.advance(.seconds(1))
        #expect(v.inputs.isEmpty, "nothing while the window moves")
        drag.release()
        clock.advance()
        #expect(v.inputs == ["resize 90x20"])
        // Back at the size sent: nothing.
        s.fit(area: CGSize(width: 727, height: 335), cell: Self.cell)
        clock.advance()
        #expect(v.inputs == ["resize 90x20"])
        // The appearance changes: the view takes the theme as its input.
        s.setTheme(.testDark)
        await until { v.themes == [.testDark] }
        #expect(c.openedThemes.count == 1)
    }

    @Test func aTabsViewIsNotSizedThisWay() async {
        let c = FakeViewClient()
        let s = TabTerminalSession(client: c, machineId: "m", tabId: "t1", theme: .test, makeSurface: Surfaces().factory)
        s.fit(area: CGSize(width: 800, height: 480), cell: Self.cell)
        for _ in 0..<10 { await Task.yield() }
        #expect(c.opened.isEmpty && c.openedTerminal.isEmpty && s.phase == .idle)
    }
}
