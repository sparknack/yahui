import Testing
@testable import PaneLayout

/// The plate header in a narrow pane: the controls never run past the pane;
/// they go into "…" by priority, Close and the chat/terminal switch last.
@Suite("Header fit")
struct HeaderFitTests {
    let all = HeaderControl.allCases

    @Test func wideHeadersShowEveryControl() {
        for w in [480.0, 360, 280] {
            let f = HeaderControl.fit(present: all, width: w)
            #expect(f.shown == all && !f.overflow, "width \(w)")
        }
    }

    @Test func narrowHeadersKeepCloseAndTheSwitchLast() {
        let f = HeaderControl.fit(present: all, width: 220)
        #expect(f.overflow)
        #expect(f.shown == [.mode, .maximize, .close])
        let g = HeaderControl.fit(present: all, width: 200)
        #expect(g.overflow && g.shown == [.mode, .close])
        let h = HeaderControl.fit(present: all, width: 120)
        #expect(h.overflow && h.shown.isEmpty, "only the title's start and …")
    }

    @Test func whatIsShownAlwaysFits() {
        for w in stride(from: 60.0, through: 600, by: 10) {
            let f = HeaderControl.fit(present: all, width: w)
            let used = 90 + Double(f.shown.count + (f.overflow ? 1 : 0)) * 28
            #expect(used <= max(w, 90 + 28), "width \(w): \(f)")
        }
    }

    @Test func hiddenControlsTakeNoRoom() {
        let f = HeaderControl.fit(present: [.splitRight, .splitDown, .maximize, .close], width: 220)
        #expect(f.shown == [.splitRight, .splitDown, .maximize, .close] && !f.overflow)
    }
}
