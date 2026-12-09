#if os(macOS)
import AppKit
import AppState
import SwiftUI
import Testing
@testable import ShellUI

/// The Test Run bar's track (the timeline and the forks under it) is laid out for the width it is
/// offered. 1584d7de measured the track's width after layout and gave it back as the forks' frame:
/// the bar's minimum width became the width it was last laid out at, and in the window's split
/// view every constraint pass changed the column's minimum again, until AppKit raised "more Update
/// Constraints in Window passes than there are views in the window" and the app aborted.
@Suite("Test Run track") @MainActor
struct TestRunTrackTests {
    /// 120 points; point 10 has 4 branches and point 12 one, so point 10's dots have two points'
    /// room: two columns on a wide track, one on a narrow one.
    private static let state: TestRunState = {
        let branches = [10: 4, 12: 1]
        let timeline = (0..<120).map { i in
            TestRunPoint(id: "p\(i)", kind: "k", wait: branches[i] != nil,
                         branches: (0..<(branches[i] ?? 0)).map { TestRunBranch(rule: $0 + 1, match: "key \($0)", takes: true) })
        }
        return TestRunState(recording: "r", index: 5, total: 120, timeline: timeline)
    }()

    /// The track as a window's content, `width` wide (the window keeps its size).
    private func track(width: CGFloat) -> (NSWindow, NSHostingController<TestRunTrack>) {
        let host = NSHostingController(rootView: TestRunTrack(state: Self.state, chosenType: nil, dragged: .constant(nil),
                                                              hovered: .constant(nil)) { _ in })
        host.sizingOptions = []
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: width, height: 80),
                              styleMask: [.titled, .resizable], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentViewController = host
        window.setContentSize(NSSize(width: width, height: 80))
        return (window, host)
    }

    /// The fork rows on a track `width` wide (the track is inset 6 pt on each side).
    private func rows(_ width: CGFloat) -> Int {
        TestRunForks.rows(TestRunForks.layout(Self.state.timeline, total: Self.state.total, width: Double(width - 12)))
    }

    @Test func itsMinimumWidthIsNotTheWidthItWasLaidOutAt() {
        let (window, host) = track(width: 800)
        defer { window.close() }
        // Laid out, and again after the views' geometry reactions ran.
        for _ in 0..<3 {
            window.layoutIfNeeded()
            RunLoop.main.run(until: Date().addingTimeInterval(0.1))
        }
        #expect(host.view.frame.width == 800)
        let least = host.sizeThatFits(in: .zero)
        #expect(least.width < 100, "laid out 800 pt wide, the track asks for at least \(least.width) pt")
    }

    @Test func itsForksTakeTheRowsOfTheOfferedWidthInOnePass() {
        let (window, host) = track(width: 600)
        defer { window.close() }
        #expect(rows(900) == 2 && rows(240) == 4, "the test's points: \(rows(900)) and \(rows(240)) rows")
        // Sized without a layout pass in between: each offer gets its own rows.
        let wide = host.sizeThatFits(in: CGSize(width: 900, height: 400))
        let narrow = host.sizeThatFits(in: CGSize(width: 240, height: 400))
        #expect(wide.width == 900 && narrow.width == 240, "\(wide), \(narrow)")
        #expect(narrow.height - wide.height == CGFloat(rows(240) - rows(900)) * CGFloat(TestRunForks.cell),
                "900 wide: \(wide.height) pt high, 240 wide: \(narrow.height) pt high")
    }
}
#endif
