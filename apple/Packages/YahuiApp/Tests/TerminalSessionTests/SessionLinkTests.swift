import AppState
import Foundation
import Testing
@testable import TerminalSession

/// A terminal view's link reaches the pool's opener with its session's machine, its terminal, the
/// link's text and what the user asked.
@Suite("Terminal links") @MainActor
struct SessionLinkTests {
    /// A surface that keeps the link handler its session gives it.
    @MainActor final class LinkingSurface: TerminalSurface {
        var handler: TerminalLinkHandler?
        func setLinkHandler(_ handler: TerminalLinkHandler?) { self.handler = handler }
        func prepareRepaint() {}
        func feed(_ data: Data) {}
        func pinGrid(cols: Int, rows: Int) {}
        func close() {}
    }

    struct Link: Equatable {
        var machineId, terminalId, text: String
        var intent: LinkIntent
    }

    @MainActor final class Made {
        var surfaces: [String: LinkingSurface] = [:]
        var links: [Link] = []
        var factory: SurfaceFactory {
            { [self] id, _, _ in
                let s = LinkingSurface()
                self.surfaces[id] = s
                return s
            }
        }
    }

    private func until(_ cond: () -> Bool, sourceLocation: SourceLocation = #_sourceLocation) async {
        let deadline = ContinuousClock.now + .seconds(20)
        while ContinuousClock.now < deadline {
            if cond() { return }
            await Task.yield()
            try? await Task.sleep(for: .milliseconds(2))
        }
        if !cond() { Issue.record("timed out waiting for the condition", sourceLocation: sourceLocation) }
    }

    @Test func aSurfacesLinkReachesThePoolsOpener() async throws {
        let c = FakeViewClient()
        c.mode = .rendered
        c.members = [ViewMemberSize(terminalId: "x1", cols: 40, rows: 12), ViewMemberSize(terminalId: "x2", cols: 39, rows: 12)]
        let made = Made()
        let pool = TerminalSessionPool(makeSurface: made.factory)
        pool.onOpenLink = { m, t, text, intent in made.links.append(Link(machineId: m, terminalId: t, text: text, intent: intent)) }
        let s = try #require(pool.display(client: c, machineId: "m1", tabId: "t1", theme: .test))
        s.open(cols: 80, rows: 12)
        await until { s.phase == .open && made.surfaces.count == 2 }

        let osc8 = TerminalLinkHit(text: "https://example.com/a?b=1", osc8: true,
                                   start: ViewportCell(col: 0, row: 1), end: ViewportCell(col: 3, row: 1))
        let path = TerminalLinkHit(text: "./x/y.rs:3", osc8: false, start: ViewportCell(col: 9, row: 2), end: ViewportCell(col: 18, row: 2))
        #expect(await made.surfaces["x2"]?.handler?(osc8, nil, nil, .open) == true)
        #expect(await made.surfaces["x1"]?.handler?(path, nil, path.text, .copy) == true)
        #expect(await made.surfaces["x1"]?.handler?(path, nil, nil, .menu(CGPoint(x: 120, y: 40))) == true)
        #expect(made.links.count == 3)
        #expect(made.links == [Link(machineId: "m1", terminalId: "x2", text: "https://example.com/a?b=1", intent: .open),
                               Link(machineId: "m1", terminalId: "x1", text: "./x/y.rs:3", intent: .copy),
                               Link(machineId: "m1", terminalId: "x1", text: "./x/y.rs:3", intent: .menu(CGPoint(x: 120, y: 40)))])
        // The text is the hit's, known at once.
        #expect(s.resolveLink(terminalId: "x1", path).now == "./x/y.rs:3")
    }
}
