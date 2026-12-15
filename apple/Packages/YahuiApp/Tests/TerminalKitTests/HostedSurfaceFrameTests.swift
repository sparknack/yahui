#if os(macOS)
import AppKit
import AppState
import Foundation
import TerminalSession
import Testing
@testable import TerminalKit

/// A rendered frame places every row with a cursor move, so the terminal here holds no wraps: a
/// URL the terminal wrapped is matched on each row by itself, up to the row's edge. The hosted
/// surface tells its session the grid and the frame it shows, for the reads that join the rows.
@MainActor @Suite("Hosted surface frame")
struct HostedSurfaceFrameTests {
    @Test func aWrappedURLOfARenderedFrameIsMatchedPerRowAndTheFrameIsTold() async throws {
        let s = HostedSurface(terminalId: "x1", mode: .rendered, runtime: try GhosttyRuntime(configText: GhosttyRuntime.defaultConfig))
        defer { s.close() }
        s.view.setFrameSize(NSSize(width: 1600, height: 400))
        s.pinGrid(cols: 20, rows: 4)
        let facts = TerminalFrameFacts(topRow: 100, contentRevision: 7)
        s.noteFrame(facts)
        // see https://ex.com/a|
        // aaa/b.html ok
        let frame = "\u{1b}[2J\u{1b}[1;1Hsee https://ex.com/a\u{1b}[2;1Haaa/b.html ok"
        await withCheckedContinuation { c in s.view.feed(Data(frame.utf8)) { @Sendable in c.resume() } }

        let source = try #require((s as any TerminalSurface) as? any TerminalFrameSource)
        #expect(source.grid?.cols == 20 && source.grid?.rows == 4)
        #expect(source.frameFacts == facts)

        let first = try #require(s.view.link(at: point(s, 19, 0)))
        #expect(first == TerminalLinkHit(text: "https://ex.com/a", osc8: false,
                                         start: ViewportCell(col: 4, row: 0), end: ViewportCell(col: 19, row: 0)))
        let second = try #require(s.view.link(at: point(s, 0, 1)))
        #expect(second == TerminalLinkHit(text: "aaa/b.html", osc8: false,
                                          start: ViewportCell(col: 0, row: 1), end: ViewportCell(col: 9, row: 1)))
        #expect(WrappedLink.reads(first, cols: 20, rows: 4, facts: facts) != nil)
        #expect(WrappedLink.reads(second, cols: 20, rows: 4, facts: facts) != nil)
    }

    /// The middle of a cell in the view's points from its top left.
    private func point(_ s: HostedSurface, _ col: Int, _ row: Int) -> CGPoint {
        let z = s.view.viewSize()!
        let scale = NSScreen.main?.backingScaleFactor ?? 2
        return CGPoint(x: (CGFloat(col) + 0.5) * CGFloat(z.cellWidthPx) / scale,
                       y: (CGFloat(row) + 0.5) * CGFloat(z.cellHeightPx) / scale)
    }
}
#endif
