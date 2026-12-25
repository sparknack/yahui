import Testing
@testable import ChatHost

/// A popup list's pointer highlight (`PopupRowHover`).
@Suite struct PopupRowHoverTests {
    /// Between two rows the pointer is on no row; the highlight stays on the row it left until the next row takes
    /// it. Before: leaving a row gave the highlight up, so it jumped to the chosen row on the way to the next one.
    @Test func theHighlightStaysOnTheRowLeftUntilAnotherRowTakesIt() {
        var h: String?
        h = PopupRowHover.next(h, .rowEntered("a"))
        #expect(h == "a")
        h = PopupRowHover.next(h, .rowLeft("a"))
        #expect(h == "a")
        h = PopupRowHover.next(h, .rowEntered("b"))
        #expect(h == "b")
        // A late leave of the row before does not take it from the new one.
        h = PopupRowHover.next(h, .rowLeft("a"))
        #expect(h == "b")
    }

    @Test func leavingTheListGivesTheHighlightBack() {
        var h = PopupRowHover.next(nil, .rowEntered("a"))
        h = PopupRowHover.next(h, .rowLeft("a"))
        h = PopupRowHover.next(h, .listLeft)
        #expect(h == nil)
    }
}
