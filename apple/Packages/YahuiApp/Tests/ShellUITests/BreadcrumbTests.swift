import Foundation
import Testing
@testable import AppState
@testable import ShellUI

/// A search hit's path on one line (`Breadcrumb`): how the segments share the width, and which part of a cut one
/// stays in view.
@Suite("Breadcrumb")
struct BreadcrumbTests {
    @Test func allFit() {
        #expect(Breadcrumb.share([40, 80, 30], available: 200, minimum: 36) == [40, 80, 30])
    }

    @Test func oneLongTakesWhatTheOthersLeave() {
        #expect(Breadcrumb.share([40, 400, 30], available: 200, minimum: 36) == [40, 130, 30])
    }

    @Test func allLongShareEqually() {
        #expect(Breadcrumb.share([300, 400, 500], available: 300, minimum: 36) == [100, 100, 100])
    }

    @Test func oneVeryShortAmongLongOnes() {
        // The short one keeps its width; the long ones end the same length.
        #expect(Breadcrumb.share([300, 20, 500, 400], available: 320, minimum: 36) == [100, 20, 100, 100])
    }

    @Test func tooNarrowForAnythingButMinimums() {
        // Each keeps its minimum (or its own width when less), even past the room.
        #expect(Breadcrumb.share([300, 20, 500], available: 40, minimum: 36) == [36, 20, 36])
    }

    @Test func theMatchStaysInViewOfACutSegment() {
        // At the start: cut the end.
        let start = Breadcrumb.window(length: 40, keep: 10, match: 2..<6)
        #expect(start.range == 0..<10 && !start.head && start.tail)
        // At the end: cut the start.
        let end = Breadcrumb.window(length: 40, keep: 10, match: 34..<38)
        #expect(end.range == 30..<40 && end.head && !end.tail)
        // In the middle: cut both ends around it.
        let middle = Breadcrumb.window(length: 40, keep: 10, match: 20..<24)
        #expect(middle.range == 17..<27 && middle.head && middle.tail)
        // No match: cut the end; room for all: nothing cut.
        #expect(Breadcrumb.window(length: 40, keep: 10, match: nil).range == 0..<10)
        let all = Breadcrumb.window(length: 8, keep: 10, match: 2..<4)
        #expect(all.range == 0..<8 && !all.head && !all.tail)
    }

    @Test func aSegmentsExtraFollowsItsTextWithItsMatch() {
        let t = BreadcrumbText(SearchSegment(role: .workspace, text: "login", matched: [],
                                             extra: SearchExtra(text: "feature/login", matched: [SearchRange(start: 0, length: 7)])))
        #expect(t.text == "login  feature/login" && t.extraStart == 7 && t.matched == [7..<14])
    }
}
